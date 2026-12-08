//! Downloads artwork pictures. The URLs come from order data, so they are treated as untrusted:
//! HTTPS only, public addresses only, bounded size, and no Industry token is ever attached.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

const MAX_BYTES: usize = 25 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FetchError {
    InvalidUrl,
    BlockedHost,
    Http,
    Network,
    TooLarge,
}

impl FetchError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidUrl => "ARTWORK_URL",
            Self::BlockedHost => "ARTWORK_BLOCKED_HOST",
            Self::Http => "ARTWORK_HTTP",
            Self::Network => "ARTWORK_NETWORK",
            Self::TooLarge => "ARTWORK_TOO_LARGE",
        }
    }
}

#[async_trait]
pub trait Fetcher: Send + Sync {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError>;
}

/// Turns a stored link into the picture link industry-fe displays (Nextcloud share, Google Drive).
pub fn picture_url(raw: &str) -> Result<Url, FetchError> {
    let mut url = Url::parse(raw.trim().trim_matches('"')).map_err(|_| FetchError::InvalidUrl)?;
    check(&url)?;
    let segments: Vec<String> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    if url.host_str() == Some("drive.google.com") {
        let id = segments
            .iter()
            .position(|s| s == "d")
            .and_then(|i| segments.get(i + 1).cloned())
            .or_else(|| {
                url.query_pairs()
                    .find(|(k, _)| k == "id")
                    .map(|(_, v)| v.into_owned())
            });
        if let Some(id) = id {
            url.set_path("/thumbnail");
            url.query_pairs_mut()
                .clear()
                .append_pair("id", &id)
                .append_pair("sz", "w1000");
        }
    } else if let Some(share) = segments.iter().position(|s| s == "s") {
        let tail = &segments[share + 1..];
        if tail.len() == 1 || (tail.len() == 2 && ["preview", "download"].contains(&&*tail[1])) {
            let path = format!("/{}/preview", segments[..share + 2].join("/"));
            url.set_path(&path);
        }
    }
    Ok(url)
}

fn check(url: &Url) -> Result<(), FetchError> {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(FetchError::InvalidUrl);
    }
    // IP literals never reach the DNS resolver, so they are checked here.
    let ip = match url.host() {
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip),
        Some(Host::Domain(_)) => return Ok(()),
        None => return Err(FetchError::InvalidUrl),
    };
    if is_public(ip) {
        Ok(())
    } else {
        Err(FetchError::BlockedHost)
    }
}

pub(super) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            // Global unicast is 2000::/3; everything else is local, private or special.
            None => v6.segments()[0] & 0xe000 == 0x2000,
        },
    }
}

struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if found.is_empty() {
                return Err("blocked host".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

pub struct HttpFetcher(reqwest::Client);

impl HttpFetcher {
    pub fn new() -> Result<Self, reqwest::Error> {
        let redirects = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS || check(attempt.url()).is_err() {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        Ok(Self(
            reqwest::Client::builder()
                .dns_resolver(Arc::new(PublicOnly))
                // A proxy would resolve names itself and bypass the address filter.
                .no_proxy()
                .redirect(redirects)
                .timeout(TIMEOUT)
                .build()?,
        ))
    }
}

#[async_trait]
impl Fetcher for HttpFetcher {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let mut response = self
            .0
            .get(picture_url(url)?)
            .send()
            .await
            .map_err(|_| FetchError::Network)?;
        if !response.status().is_success() {
            return Err(FetchError::Http);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| FetchError::Network)? {
            if body.len() + chunk.len() > MAX_BYTES {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}
