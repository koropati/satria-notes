use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use async_trait::async_trait;
use image::{ImageFormat, ImageReader, Limits};

use crate::domain::DomainError;
use crate::domain::media::{BlobStore, ImageProcessor, ProcessedImage};

/// Blobs under `MEDIA_DIR/<user_id>/<file>`; keys are generated server-side and re-validated
/// here so a bad key can never escape the root.
pub struct FsBlobStore {
    root: PathBuf,
}

impl FsBlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, key: &str) -> Result<PathBuf, DomainError> {
        let ok = !key.is_empty()
            && key.split('/').count() == 2
            && key.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with('.')
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            });
        if !ok {
            return Err(DomainError::internal(format!("invalid blob key {key:?}")));
        }
        Ok(self.root.join(key))
    }
}

fn age_secs(modified: std::io::Result<SystemTime>) -> u64 {
    modified
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map_or(0, |d| d.as_secs())
}

#[async_trait]
impl BlobStore for FsBlobStore {
    async fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DomainError> {
        let path = self.path(key)?;
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(DomainError::internal)?;
        }
        // Write-then-rename: readers never see a half-written file.
        let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::now_v7()));
        tokio::fs::write(&tmp, bytes)
            .await
            .map_err(DomainError::internal)?;
        tokio::fs::rename(&tmp, &path)
            .await
            .map_err(DomainError::internal)
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, DomainError> {
        match tokio::fs::read(self.path(key)?).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(DomainError::internal(e)),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), DomainError> {
        match tokio::fs::remove_file(self.path(key)?).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(DomainError::internal(e)),
        }
    }

    async fn list(&self) -> Result<Vec<(String, u64)>, DomainError> {
        let mut out = vec![];
        let mut users = match tokio::fs::read_dir(&self.root).await {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(DomainError::internal(e)),
        };
        while let Some(user) = users.next_entry().await.map_err(DomainError::internal)? {
            if !user.file_type().await.is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let mut files = tokio::fs::read_dir(user.path())
                .await
                .map_err(DomainError::internal)?;
            while let Some(f) = files.next_entry().await.map_err(DomainError::internal)? {
                let key = format!(
                    "{}/{}",
                    user.file_name().to_string_lossy(),
                    f.file_name().to_string_lossy()
                );
                let age = age_secs(f.metadata().await.and_then(|m| m.modified()));
                out.push((key, age));
            }
        }
        Ok(out)
    }
}

/// Removes empty per-user directories left after deletions (best effort).
pub async fn prune_empty_dirs(root: &Path) {
    if let Ok(mut users) = tokio::fs::read_dir(root).await {
        while let Ok(Some(u)) = users.next_entry().await {
            let _ = tokio::fs::remove_dir(u.path()).await;
        }
    }
}

const MAX_DIMENSION: u32 = 12_000;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;
pub const THUMB_SIZE: u32 = 480;

/// Pure-Rust decoders only (no C image libraries). Thumbnails are lossless WebP: the `image`
/// crate cannot encode lossy WebP without libwebp.
pub struct RustImageProcessor;

impl ImageProcessor for RustImageProcessor {
    fn process(&self, bytes: &[u8]) -> Result<ProcessedImage, DomainError> {
        let unsupported =
            || DomainError::Validation("only JPEG, PNG, WebP and GIF images are allowed".into());
        // Trust the bytes, not the client's Content-Type or file name.
        let (mime, format) = match infer::get(bytes).map(|t| t.mime_type()) {
            Some("image/jpeg") => ("image/jpeg", ImageFormat::Jpeg),
            Some("image/png") => ("image/png", ImageFormat::Png),
            Some("image/webp") => ("image/webp", ImageFormat::WebP),
            Some("image/gif") => ("image/gif", ImageFormat::Gif),
            _ => return Err(unsupported()),
        };
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_DIMENSION);
        limits.max_image_height = Some(MAX_DIMENSION);
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limits);
        let img = reader
            .decode()
            .map_err(|_| DomainError::Validation("the image could not be decoded".into()))?;

        // Re-encoding drops EXIF (GPS etc.) from the thumbnail.
        let thumb = img.thumbnail(THUMB_SIZE, THUMB_SIZE).to_rgba8();
        let mut thumb_webp = Vec::new();
        thumb
            .write_to(&mut Cursor::new(&mut thumb_webp), ImageFormat::WebP)
            .map_err(DomainError::internal)?;
        Ok(ProcessedImage {
            mime,
            width: img.width(),
            height: img.height(),
            thumb_webp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn thumbnails_keep_aspect_and_are_webp() {
        let p = RustImageProcessor.process(&png(1200, 600)).unwrap();
        assert_eq!((p.mime, p.width, p.height), ("image/png", 1200, 600));
        assert_eq!(infer::get(&p.thumb_webp).unwrap().mime_type(), "image/webp");
        let t = image::load_from_memory(&p.thumb_webp).unwrap();
        assert_eq!((t.width(), t.height()), (480, 240));
    }

    #[test]
    fn rejects_non_images_and_lies() {
        assert!(
            RustImageProcessor
                .process(b"<svg onload=alert(1)>")
                .is_err()
        );
        assert!(RustImageProcessor.process(b"%PDF-1.7 ...").is_err());
        let mut truncated = png(64, 64);
        truncated.truncate(40);
        assert!(RustImageProcessor.process(&truncated).is_err());
    }

    #[test]
    fn rejects_oversized_dimensions() {
        // Valid but wider than MAX_DIMENSION: refused by the decoder limits.
        assert!(
            RustImageProcessor
                .process(&png(MAX_DIMENSION + 1, 1))
                .is_err()
        );
        assert!(RustImageProcessor.process(&png(MAX_DIMENSION, 1)).is_ok());
    }

    #[tokio::test]
    async fn blob_keys_cannot_escape_root() {
        let dir = std::env::temp_dir().join(format!("blobs-{}", uuid::Uuid::now_v7()));
        let s = FsBlobStore::new(&dir);
        s.put("u1/a.bin", b"hello").await.unwrap();
        assert_eq!(s.get("u1/a.bin").await.unwrap().unwrap(), b"hello");
        assert_eq!(s.list().await.unwrap().len(), 1);
        for bad in [
            "../etc/passwd",
            "u1/../../x",
            "/abs/x",
            "u1/.hidden",
            "a/b/c",
            "nodir",
        ] {
            assert!(s.put(bad, b"x").await.is_err(), "{bad}");
        }
        s.delete("u1/a.bin").await.unwrap();
        assert!(s.get("u1/a.bin").await.unwrap().is_none());
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
}
