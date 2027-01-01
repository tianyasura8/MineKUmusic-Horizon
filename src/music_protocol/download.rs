//! Secure server-delivered audio downloader mirroring `ServerAudioDownload.kt`:
//! - Allowed domains: `music.126.net`, `music.163.com`, `qqmusic.qq.com`, `tc.qq.com`
//! - `http`/`https` ports 80/443 only, no userInfo, URL length <= 8192
//! - Up to 6 manual redirects, max body 64 MiB
//! - Rejects non-public IPs (loopback, RFC1918, link-local, ULA, multicast)
//! - Detects Clash/TUN Fake-IP (`198.18.0.0/15`), cross-checks reference hosts, and upgrades to HTTPS.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::time::Duration;
use thiserror::Error;

pub const ALLOWED_DOMAINS: &[&str] = &[
    "music.126.net",
    "music.163.com",
    "qqmusic.qq.com",
    "tc.qq.com",
];
pub const REFERENCE_HOSTS: &[&str] = &["y.qq.com", "m10.music.126.net", "music.163.com"];
pub const MAX_URL_LENGTH: usize = 8192;
pub const MAX_REDIRECTS: usize = 6;
pub const MAX_AUDIO_BYTES: usize = 64 * 1024 * 1024; // 64 MiB

#[derive(Debug, Error)]
pub enum AudioDownloadError {
    #[error("URL exceeds max length ({0} > {MAX_URL_LENGTH})")]
    UrlTooLong(usize),
    #[error("invalid URL syntax: {0}")]
    InvalidUrl(String),
    #[error("disallowed scheme: {0}")]
    DisallowedScheme(String),
    #[error("URL must not contain userinfo")]
    UserInfoForbidden,
    #[error("disallowed port: {0}")]
    DisallowedPort(u16),
    #[error("host is not in allowed music CDN allowlist: {0}")]
    DisallowedHost(String),
    #[error("resolved non-public IP address {ip} for host {host}")]
    NonPublicIp { host: String, ip: IpAddr },
    #[error("fake-IP environment detected but reference cross-check failed for {0}")]
    FakeIpRejected(String),
    #[error("too many redirects (> {MAX_REDIRECTS})")]
    TooManyRedirects,
    #[error("audio stream exceeds 64 MiB safety limit")]
    BodyTooLarge,
    #[error("HTTP error {status}: {message}")]
    Http { status: u16, message: String },
    #[error("I/O error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlValidation {
    pub normalized_url: String,
    pub host: String,
    pub port: u16,
    pub is_https: bool,
    pub fake_ip_upgraded: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadedAudio {
    pub final_url: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

/// Validates and downloads server-pushed music audio safely.
pub struct ServerAudioDownload;

impl ServerAudioDownload {
    /// Pure URL + allowlist validation (no network I/O).
    pub fn validate_url_syntax(raw_url: &str) -> Result<UrlValidation, AudioDownloadError> {
        if raw_url.len() > MAX_URL_LENGTH {
            return Err(AudioDownloadError::UrlTooLong(raw_url.len()));
        }
        let (scheme, rest) = raw_url
            .split_once("://")
            .ok_or_else(|| AudioDownloadError::InvalidUrl(raw_url.to_owned()))?;
        let scheme_lower = scheme.to_ascii_lowercase();
        let is_https = match scheme_lower.as_str() {
            "https" => true,
            "http" => false,
            other => return Err(AudioDownloadError::DisallowedScheme(other.to_owned())),
        };

        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err(AudioDownloadError::InvalidUrl(raw_url.to_owned()));
        }
        if authority.contains('@') {
            return Err(AudioDownloadError::UserInfoForbidden);
        }

        let (host_raw, port) = if let Some((h, p)) = authority.rsplit_once(':') {
            let parsed_port = p
                .parse::<u16>()
                .map_err(|_| AudioDownloadError::InvalidUrl(raw_url.to_owned()))?;
            (h, parsed_port)
        } else {
            (authority, if is_https { 443 } else { 80 })
        };

        if port != 80 && port != 443 {
            return Err(AudioDownloadError::DisallowedPort(port));
        }

        let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
        if !is_allowed_domain(&host) {
            return Err(AudioDownloadError::DisallowedHost(host));
        }

        Ok(UrlValidation {
            normalized_url: raw_url.to_owned(),
            host,
            port,
            is_https,
            fake_ip_upgraded: false,
        })
    }

    /// Resolve host DNS and enforce public-IP / Fake-IP (`198.18.0.0/15`) rules.
    pub fn validate_and_resolve(raw_url: &str) -> Result<UrlValidation, AudioDownloadError> {
        let mut parsed = Self::validate_url_syntax(raw_url)?;
        let addrs: Vec<IpAddr> = (parsed.host.as_str(), parsed.port)
            .to_socket_addrs()
            .map_err(|e| AudioDownloadError::Io(e.to_string()))?
            .map(|sa| sa.ip())
            .collect();

        if addrs.is_empty() {
            return Err(AudioDownloadError::Io(format!(
                "DNS returned no addresses for {}",
                parsed.host
            )));
        }

        let mut saw_fake_ip = false;
        for ip in &addrs {
            if is_fake_ip(*ip) {
                saw_fake_ip = true;
            } else if !is_public_ip(*ip) {
                return Err(AudioDownloadError::NonPublicIp {
                    host: parsed.host.clone(),
                    ip: *ip,
                });
            }
        }

        if saw_fake_ip {
            if !verify_fake_ip_environment() {
                return Err(AudioDownloadError::FakeIpRejected(parsed.host.clone()));
            }
            if !parsed.is_https {
                parsed.normalized_url = parsed
                    .normalized_url
                    .replacen("http://", "https://", 1);
                parsed.is_https = true;
                parsed.port = 443;
                parsed.fake_ip_upgraded = true;
            }
        }

        Ok(parsed)
    }

    /// Perform full validated HTTP(S) download with manual redirect verification (<= 6 hops, <= 64 MiB).
    pub fn download(raw_url: &str) -> Result<DownloadedAudio, AudioDownloadError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .redirects(0)
            .build();

        let mut current = raw_url.to_owned();
        for _hop in 0..=MAX_REDIRECTS {
            let validated = Self::validate_and_resolve(&current)?;
            let resp = match agent
                .get(&validated.normalized_url)
                .set("User-Agent", "MineKUmusic-rs/1.0 (Horizon 26.3)")
                .call()
            {
                Ok(r) => r,
                Err(ureq::Error::Status(code, r)) if (300..400).contains(&code) => {
                    if let Some(loc) = r.header("Location") {
                        current = loc.to_owned();
                        continue;
                    }
                    return Err(AudioDownloadError::Http {
                        status: code,
                        message: "redirect without Location header".into(),
                    });
                }
                Err(ureq::Error::Status(code, r)) => {
                    return Err(AudioDownloadError::Http {
                        status: code,
                        message: r.status_text().to_owned(),
                    });
                }
                Err(ureq::Error::Transport(t)) => {
                    return Err(AudioDownloadError::Io(t.to_string()));
                }
            };

            if (300..400).contains(&resp.status()) {
                if let Some(loc) = resp.header("Location") {
                    current = loc.to_owned();
                    continue;
                }
                return Err(AudioDownloadError::Http {
                    status: resp.status(),
                    message: "redirect without Location header".into(),
                });
            }

            let content_type = resp.header("Content-Type").map(str::to_owned);
            let mut buf = Vec::new();
            let mut reader = resp.into_reader().take((MAX_AUDIO_BYTES + 1) as u64);
            reader
                .read_to_end(&mut buf)
                .map_err(|e| AudioDownloadError::Io(e.to_string()))?;
            if buf.len() > MAX_AUDIO_BYTES {
                return Err(AudioDownloadError::BodyTooLarge);
            }
            return Ok(DownloadedAudio {
                final_url: validated.normalized_url,
                content_type,
                bytes: buf,
            });
        }

        Err(AudioDownloadError::TooManyRedirects)
    }
}

pub fn is_allowed_domain(host: &str) -> bool {
    ALLOWED_DOMAINS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}

/// RFC 2544 / Clash TUN Fake-IP block: `198.18.0.0/15` (`198.18.0.0` - `198.19.255.255`).
pub fn is_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 198 && (b == 18 || b == 19)
        }
        IpAddr::V6(_) => false,
    }
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64.0.0/10
        || (a == 198 && (b == 18 || b == 19))    // Benchmark / Fake-IP
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00 // Unique local fc00::/7
        || (seg0 & 0xffc0) == 0xfe80) // Link-local fe80::/10
}

fn verify_fake_ip_environment() -> bool {
    REFERENCE_HOSTS.iter().any(|host| {
        (*host, 443)
            .to_socket_addrs()
            .map(|addrs| addrs.into_iter().any(|sa| is_fake_ip(sa.ip())))
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_allowed_domains_and_blocks_ssrf() {
        assert!(
            ServerAudioDownload::validate_url_syntax("https://m10.music.126.net/a.mp3").is_ok()
        );
        assert!(
            ServerAudioDownload::validate_url_syntax("http://dl.stream.qqmusic.qq.com/a.flac")
                .is_ok()
        );
        assert!(matches!(
            ServerAudioDownload::validate_url_syntax("https://user:pass@music.126.net/a.mp3"),
            Err(AudioDownloadError::UserInfoForbidden)
        ));
        assert!(matches!(
            ServerAudioDownload::validate_url_syntax("https://music.126.net:8080/a.mp3"),
            Err(AudioDownloadError::DisallowedPort(8080))
        ));
        assert!(matches!(
            ServerAudioDownload::validate_url_syntax("https://evil.example.com/a.mp3"),
            Err(AudioDownloadError::DisallowedHost(_))
        ));
    }

    #[test]
    fn detects_fake_ip_and_private_ips() {
        assert!(is_fake_ip(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 42))));
        assert!(!is_public_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(!is_public_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))));
        assert!(is_public_ip(IpAddr::V4(Ipv4Addr::new(114, 114, 114, 114))));
    }
}
