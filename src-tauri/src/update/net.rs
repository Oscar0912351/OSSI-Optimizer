//! GitHub for updates (08 §7.1, §8): `latest.json` and the installer of the
//! newest release. Redirects are followed by hand, at most five, and every
//! address must be https on `github.com` or GitHub's file servers.

use std::time::Instant;

use super::UpdateError;
use crate::http::{self, ChunkSink, StreamError};

pub const MANIFEST_URL: &str =
    "https://github.com/Oscar0912351/optimizer/releases/latest/download/latest.json";
const MAX_REDIRECTS: usize = 5;

/// The host and path of an address updates may come from. Anything with a
/// scheme other than https, a port, a user name or another host is refused.
pub fn target(url: &str) -> Option<(String, String)> {
    let rest = url.trim().strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    let host = host.to_ascii_lowercase();
    let label_ok = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let allowed = host == "github.com"
        || host
            .strip_suffix(".githubusercontent.com")
            .is_some_and(|sub| sub.split('.').all(label_ok));
    if !allowed {
        return None;
    }
    let tail = tail.split('#').next().unwrap_or("");
    let path = match tail {
        "" => "/".to_owned(),
        t if t.starts_with('?') => format!("/{t}"),
        t => t.to_owned(),
    };
    path.bytes()
        .all(|b| b.is_ascii_graphic())
        .then_some((host, path))
}

/// Resolves a redirect answer to the next allowed host and path.
fn redirect(
    refused: &impl Fn(&str) -> UpdateError,
    host: &str,
    location: Option<String>,
) -> Result<(String, String), UpdateError> {
    let location = location.ok_or_else(|| UpdateError::Network {
        message: format!("{host} redirected without an address"),
    })?;
    let next = if location.starts_with('/') {
        format!("https://{host}{location}")
    } else {
        location
    };
    target(&next).ok_or_else(|| refused(&next))
}

/// Fetches `url` into memory, following redirects to allowed addresses only.
/// `progress` hears the bytes read so far and the size the server announced.
/// The whole request, including every redirect, ends at `deadline`.
pub fn fetch(
    url: &str,
    accept: &str,
    limit: usize,
    deadline: Instant,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, UpdateError> {
    let refused = |address: &str| UpdateError::Manifest {
        message: format!("{address} is not an address updates may come from"),
    };
    let (mut host, mut path) = target(url).ok_or_else(|| refused(url))?;
    for _ in 0..=MAX_REDIRECTS {
        let mut body = Vec::new();
        let response = http::download_stream(
            &host,
            &path,
            accept,
            limit as u64,
            deadline,
            &mut |chunk, read, total| {
                body.extend_from_slice(chunk);
                progress(read, total);
                Ok(())
            },
        )
        .map_err(|error| match error {
            StreamError::Http(message) => UpdateError::Network { message },
            StreamError::Sink(message) => UpdateError::Local { message },
        })?;
        match response.status {
            200 => return Ok(body),
            301 | 302 | 303 | 307 | 308 => {
                (host, path) = redirect(&refused, &host, response.location)?;
            }
            404 if url == MANIFEST_URL => return Err(UpdateError::NoRelease),
            status => {
                return Err(UpdateError::Network {
                    message: format!("{host} answered {status}"),
                })
            }
        }
    }
    Err(UpdateError::Network {
        message: "too many redirects".into(),
    })
}

/// Fetches `url` straight into `on_chunk`, following redirects to allowed
/// addresses only. The whole download ends at `deadline`. Nothing is kept in
/// memory here.
pub fn download(
    url: &str,
    accept: &str,
    limit: u64,
    deadline: Instant,
    on_chunk: ChunkSink<'_>,
) -> Result<(), UpdateError> {
    let refused = |address: &str| UpdateError::Manifest {
        message: format!("{address} is not an address updates may come from"),
    };
    let (mut host, mut path) = target(url).ok_or_else(|| refused(url))?;
    for _ in 0..=MAX_REDIRECTS {
        let response = http::download_stream(&host, &path, accept, limit, deadline, on_chunk)
            .map_err(|error| match error {
                StreamError::Http(message) => UpdateError::Network { message },
                StreamError::Sink(message) => UpdateError::Local { message },
            })?;
        match response.status {
            200 => return Ok(()),
            301 | 302 | 303 | 307 | 308 => {
                (host, path) = redirect(&refused, &host, response.location)?;
            }
            status => {
                return Err(UpdateError::Network {
                    message: format!("{host} answered {status}"),
                })
            }
        }
    }
    Err(UpdateError::Network {
        message: "too many redirects".into(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn only_github_over_https() {
        assert_eq!(
            target(MANIFEST_URL),
            Some((
                "github.com".into(),
                "/Oscar0912351/optimizer/releases/latest/download/latest.json".into()
            ))
        );
        assert_eq!(
            target("https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=a%2Bb#x"),
            Some((
                "release-assets.githubusercontent.com".into(),
                "/github-production-release-asset/1/2?sp=r&sig=a%2Bb".into()
            ))
        );
        assert_eq!(
            target("https://objects.githubusercontent.com?x=1"),
            Some(("objects.githubusercontent.com".into(), "/?x=1".into()))
        );
        for bad in [
            "http://github.com/Oscar0912351/optimizer/x.exe",
            "https://evil.example/setup.exe",
            "https://notgithub.com/setup.exe",
            "https://github.com.evil.example/x",
            "https://githubusercontent.com/x",
            "https://evil.githubusercontent.com.example/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://github.com/a b",
            "https://github.com/a\r\nHost: evil",
            "https://github.com/æ",
            "https://.githubusercontent.com/x",
            "file:///C:/Windows/calc.exe",
        ] {
            assert_eq!(target(bad), None, "{bad}");
        }
    }

    /// Reaches the real GitHub; run by hand with `--ignored`. Before the
    /// first release the answer is `NoRelease`.
    #[test]
    #[ignore = "network"]
    fn reaches_the_manifest() {
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        match fetch(
            MANIFEST_URL,
            "application/json",
            1 << 20,
            deadline,
            &mut |_, _| {},
        ) {
            Ok(body) => assert!(!body.is_empty()),
            Err(UpdateError::NoRelease) => {}
            Err(error) => panic!("{error}"),
        }
    }
}
