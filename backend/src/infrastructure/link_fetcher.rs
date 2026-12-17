//! Fetches OpenGraph metadata and preview images from user-supplied URLs without letting them
//! reach internal services (SSRF): only http(s) on 80/443, only public IPs (checked after DNS,
//! and the connection uses exactly the vetted addresses), every redirect hop re-checked.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::{Url, redirect::Policy};
use scraper::{Html, Selector};

use crate::domain::DomainError;
use crate::domain::media::{LinkFetcher, PageMeta};

const MAX_REDIRECTS: usize = 3;
const MAX_PAGE_BYTES: usize = 1024 * 1024;
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;

fn blocked(why: &str) -> DomainError {
    DomainError::Validation(format!("link not allowed: {why}"))
}

fn v4_public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || a >= 240 // reserved
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64/10
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (18..=19).contains(&b))) // benchmarking
}

/// Only globally routable unicast addresses are allowed.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_public(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4_public(v4);
            }
            let s = v6.segments();
            let global_unicast = (s[0] & 0xe000) == 0x2000; // 2000::/3
            global_unicast
                && !(s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                && !(s[0] == 0x2001 && s[1] < 0x0200) // Teredo, ORCHID, benchmarking…
                && s[0] != 0x2002 // 6to4 can tunnel to private IPv4
                && v6 != Ipv6Addr::LOCALHOST
        }
    }
}

/// Resolves with the system resolver, then drops every non-public address. reqwest connects
/// only to what this returns, so a DNS answer cannot point the request at an internal host.
struct PublicOnlyResolver;

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if addrs.is_empty() {
                return Err("host has no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

pub fn check_url(url: &Url) -> Result<(), DomainError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(blocked("only http and https"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(blocked("credentials in URL"));
    }
    if !matches!(url.port_or_known_default(), Some(80 | 443)) {
        return Err(blocked("only ports 80 and 443"));
    }
    let host = url.host_str().ok_or_else(|| blocked("no host"))?;
    // IP literals skip DNS, so they are checked here.
    if let Ok(ip) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        && !is_public(ip)
    {
        return Err(blocked("private address"));
    }
    Ok(())
}

pub struct SafeFetcher {
    client: reqwest::Client,
}

impl SafeFetcher {
    pub fn new() -> Result<Self, DomainError> {
        let client = reqwest::Client::builder()
            .dns_resolver(Arc::new(PublicOnlyResolver))
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(8))
            .user_agent("SatriaNotes-LinkPreview/1.0")
            .build()
            .map_err(DomainError::internal)?;
        Ok(Self { client })
    }

    async fn fetch(
        &self,
        url: &str,
        accept: &str,
        max_bytes: usize,
        content_ok: fn(&str) -> bool,
    ) -> Result<(Url, Vec<u8>), DomainError> {
        let mut url = Url::parse(url).map_err(|_| blocked("not a valid URL"))?;
        for _ in 0..=MAX_REDIRECTS {
            check_url(&url)?;
            let mut res = self
                .client
                .get(url.clone())
                .header(ACCEPT, accept)
                .send()
                .await
                // `without_url`: the URL is the user's private data and must not reach logs.
                .map_err(|e| {
                    DomainError::Validation(format!("fetch failed: {}", e.without_url()))
                })?;
            if res.status().is_redirection() {
                let location = res
                    .headers()
                    .get(LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .ok_or_else(|| blocked("redirect without location"))?;
                url = url.join(location).map_err(|_| blocked("bad redirect"))?;
                continue;
            }
            if !res.status().is_success() {
                return Err(DomainError::Validation(format!("HTTP {}", res.status())));
            }
            let ctype = res
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|c| c.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !content_ok(&ctype) {
                return Err(blocked("unexpected content type"));
            }
            if res.content_length().is_some_and(|n| n > max_bytes as u64) {
                return Err(blocked("response too large"));
            }
            let mut body = Vec::new();
            while let Some(chunk) = res
                .chunk()
                .await
                .map_err(|e| DomainError::Validation(format!("read failed: {}", e.without_url())))?
            {
                if body.len() + chunk.len() > max_bytes {
                    return Err(blocked("response too large"));
                }
                body.extend_from_slice(&chunk);
            }
            return Ok((url, body));
        }
        Err(blocked("too many redirects"))
    }
}

fn first(doc: &Html, selectors: &[&str], attr: Option<&str>) -> Option<String> {
    selectors.iter().find_map(|sel| {
        let sel = Selector::parse(sel).ok()?;
        let el = doc.select(&sel).next()?;
        let v = match attr {
            Some(a) => el.value().attr(a)?.to_owned(),
            None => el.text().collect::<String>(),
        };
        let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
        (!v.is_empty()).then_some(v)
    })
}

fn clip(s: String, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

fn absolute(base: &Url, href: Option<String>) -> Option<String> {
    let u = base.join(&href?).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| u.to_string())
}

pub fn parse_meta(html: &str, base: &Url) -> PageMeta {
    let doc = Html::parse_document(html);
    let content = Some("content");
    PageMeta {
        title: first(
            &doc,
            &[
                r#"meta[property="og:title"]"#,
                r#"meta[name="twitter:title"]"#,
            ],
            content,
        )
        .or_else(|| first(&doc, &["title"], None))
        .map(|t| clip(t, 300)),
        description: first(
            &doc,
            &[
                r#"meta[property="og:description"]"#,
                r#"meta[name="description"]"#,
                r#"meta[name="twitter:description"]"#,
            ],
            content,
        )
        .map(|d| clip(d, 500)),
        site_name: first(&doc, &[r#"meta[property="og:site_name"]"#], content)
            .map(|s| clip(s, 100))
            .or_else(|| base.host_str().map(str::to_owned)),
        image_url: absolute(
            base,
            first(
                &doc,
                &[
                    r#"meta[property="og:image"]"#,
                    r#"meta[property="og:image:url"]"#,
                    r#"meta[name="twitter:image"]"#,
                ],
                content,
            ),
        ),
        icon_url: absolute(
            base,
            first(
                &doc,
                &[r#"link[rel~="icon"]"#, r#"link[rel="apple-touch-icon"]"#],
                Some("href"),
            )
            .or_else(|| Some("/favicon.ico".into())),
        ),
    }
}

#[async_trait]
impl LinkFetcher for SafeFetcher {
    async fn page(&self, url: &str) -> Result<PageMeta, DomainError> {
        let (final_url, body) = self
            .fetch(
                url,
                "text/html,application/xhtml+xml",
                MAX_PAGE_BYTES,
                |c| c.starts_with("text/html") || c.starts_with("application/xhtml"),
            )
            .await?;
        Ok(parse_meta(&String::from_utf8_lossy(&body), &final_url))
    }

    async fn image(&self, url: &str) -> Result<Vec<u8>, DomainError> {
        let (_, body) = self
            .fetch(url, "image/*", MAX_IMAGE_BYTES, |c| {
                c.starts_with("image/") || c.is_empty() || c.starts_with("application/octet")
            })
            .await?;
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_classification() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.100.91",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "198.18.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "2001:db8::1",
            "2002:c0a8:0101::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip} must be blocked");
        }
        for ip in [
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip} must be allowed");
        }
    }

    #[test]
    fn url_rules() {
        for bad in [
            "file:///etc/passwd",
            "gopher://x.com/",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data",
            "https://example.com:8443/",
            "http://user:pw@example.com/",
            "http://10.0.0.1:80/",
        ] {
            assert!(check_url(&Url::parse(bad).unwrap()).is_err(), "{bad}");
        }
        for ok in [
            "https://example.com/a?b",
            "http://example.com:80/",
            "https://1.1.1.1/",
        ] {
            assert!(check_url(&Url::parse(ok).unwrap()).is_ok(), "{ok}");
        }
    }

    #[tokio::test]
    async fn refuses_internal_targets_end_to_end() {
        let f = SafeFetcher::new().unwrap();
        // A hostname that resolves to loopback is refused by the resolver, not just by URL rules.
        for url in ["http://localhost/", "http://127.0.0.1/", "http://[::1]/"] {
            assert!(f.page(url).await.is_err(), "{url}");
        }
    }

    #[test]
    fn parses_open_graph_with_fallbacks() {
        let base = Url::parse("https://blog.example.com/posts/1").unwrap();
        let html = r#"<html><head>
            <title>  Fallback   title </title>
            <meta property="og:title" content="Judul OG">
            <meta name="description" content="Deskripsi halaman">
            <meta property="og:image" content="/img/cover.jpg">
            <link rel="shortcut icon" href="https://cdn.example.com/fav.png">
        </head></html>"#;
        let m = parse_meta(html, &base);
        assert_eq!(m.title.as_deref(), Some("Judul OG"));
        assert_eq!(m.description.as_deref(), Some("Deskripsi halaman"));
        assert_eq!(m.site_name.as_deref(), Some("blog.example.com"));
        assert_eq!(
            m.image_url.as_deref(),
            Some("https://blog.example.com/img/cover.jpg")
        );
        assert_eq!(
            m.icon_url.as_deref(),
            Some("https://cdn.example.com/fav.png")
        );

        let bare = parse_meta(
            "<title>Only <b>title</b></title><meta property='og:image' content='javascript:alert(1)'>",
            &base,
        );
        assert_eq!(bare.title.as_deref(), Some("Only <b>title</b>"));
        assert_eq!(bare.image_url, None, "non-http image URLs are dropped");
        assert_eq!(
            bare.icon_url.as_deref(),
            Some("https://blog.example.com/favicon.ico")
        );
    }

    /// Needs internet: `cargo test fetches_public_page -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn fetches_public_page() {
        let f = SafeFetcher::new().unwrap();
        let m = f.page("https://www.rust-lang.org/").await.unwrap();
        assert!(m.title.unwrap().contains("Rust"));
        let icon = f.image(&m.icon_url.unwrap()).await.unwrap();
        assert!(!icon.is_empty());
    }
}
