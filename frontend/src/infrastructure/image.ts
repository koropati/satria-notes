// Profile photos: centre-cropped square, re-encoded as JPEG. Re-encoding also drops EXIF
// (location, camera) before the photo is encrypted and uploaded.
export async function squareJpeg(src: Blob, size = 256): Promise<Uint8Array<ArrayBuffer>> {
  let bmp: ImageBitmap
  try {
    bmp = await createImageBitmap(src)
  } catch {
    throw new Error('Berkas ini bukan gambar yang bisa dibaca.')
  }
  const side = Math.min(bmp.width, bmp.height)
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('Peramban tidak mendukung pengolahan gambar.')
  ctx.fillStyle = '#fff' // transparent PNGs get a white background instead of black
  ctx.fillRect(0, 0, size, size)
  ctx.drawImage(bmp, (bmp.width - side) / 2, (bmp.height - side) / 2, side, side, 0, 0, size, size)
  bmp.close()
  const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/jpeg', 0.88))
  if (!blob) throw new Error('Gagal memproses gambar.')
  return new Uint8Array(await blob.arrayBuffer())
}
