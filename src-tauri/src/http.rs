//! HTTPS through WinHTTP: Windows' own TLS and proxy settings, a 10 second
//! timeout and `User-Agent: OSSI-Optimizer/{version} (Windows)` (08 §8).
//! Only Central at `ossidev.dk` is contacted, the account's picture on the
//! identity CDN Central took it from (`account/avatar.rs`, B53), and GitHub
//! for updates (`update/net.rs`, 08 §7).

use std::time::Instant;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_FLAG_NUMBER64,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

pub const HOST: &str = "ossidev.dk";
const TIMEOUT_MS: i32 = 10_000;
/// Central's answers are small JSON.
const JSON_LIMIT: usize = 1 << 20;

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from WinHTTP and is closed once.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn opened(handle: *mut core::ffi::c_void, what: &str) -> Result<Handle, String> {
    if handle.is_null() {
        Err(format!("{what}: {}", windows::core::Error::from_thread()))
    } else {
        Ok(Handle(handle))
    }
}

struct Request<'a> {
    host: &'a str,
    method: &'a str,
    path: &'a str,
    accept: &'a str,
    bearer: Option<&'a str>,
    json: Option<&'a str>,
    /// A larger answer is an error, never cut short.
    limit: u64,
    redirects: bool,
}

/// One request to `https://ossidev.dk{path}`. The body, if any, is JSON.
pub fn request(
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json: Option<&str>,
) -> Result<Response, String> {
    send(
        &Request {
            host: HOST,
            method,
            path,
            accept: "application/json",
            bearer,
            json,
            limit: JSON_LIMIT as u64,
            redirects: true,
        },
        &mut |_, _| {},
    )
}

/// A GET to another host. Redirects are not followed, so the answer comes
/// from `host` itself.
pub fn get(host: &str, path: &str, accept: &str, limit: usize) -> Result<Response, String> {
    download(host, path, accept, limit, &mut |_, _| {})
}

/// As `get`, and `progress` hears the bytes read so far and the size the
/// server announced, if any.
pub fn download(
    host: &str,
    path: &str,
    accept: &str,
    limit: usize,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Response, String> {
    let mut out = Vec::new();
    let stream = transfer(
        &Request {
            host,
            method: "GET",
            path,
            accept,
            bearer: None,
            json: None,
            limit: limit as u64,
            redirects: false,
        },
        None,
        true,
        &mut |chunk, read, total| {
            out.extend_from_slice(chunk);
            progress(read, total);
            Ok(())
        },
    )
    .map_err(StreamError::message)?;
    Ok(Response {
        status: stream.status,
        body: out,
    })
}

/// What a streamed download answered. Only a 200 response has its body
/// passed on; redirects and errors return their status and location.
pub struct Stream {
    pub status: u32,
    pub location: Option<String>,
}

/// A streamed download failed either on the network or while writing the
/// bytes it received.
pub enum StreamError {
    Http(String),
    Sink(String),
}

impl StreamError {
    fn message(self) -> String {
        match self {
            Self::Http(message) | Self::Sink(message) => message,
        }
    }
}

/// Receives each downloaded chunk with the bytes read so far and the size the
/// server announced, if any. `Err` stops the download.
pub type ChunkSink<'a> = &'a mut dyn FnMut(&[u8], u64, Option<u64>) -> Result<(), String>;

/// Streams a GET answer to `on_chunk` instead of keeping it in memory. Stops
/// when `limit` bytes are exceeded or when `deadline` has passed.
pub fn download_stream(
    host: &str,
    path: &str,
    accept: &str,
    limit: u64,
    deadline: Instant,
    on_chunk: ChunkSink<'_>,
) -> Result<Stream, StreamError> {
    transfer(
        &Request {
            host,
            method: "GET",
            path,
            accept,
            bearer: None,
            json: None,
            limit,
            redirects: false,
        },
        Some(deadline),
        false,
        on_chunk,
    )
}

/// One header as text, or `None` when the answer does not have it.
///
/// # Safety
/// `request` is an open WinHTTP request whose response has been received.
unsafe fn header_text(request: *mut core::ffi::c_void, info: u32) -> Option<String> {
    let mut buffer = [0u16; 4096];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    WinHttpQueryHeaders(
        request,
        info,
        PCWSTR::null(),
        Some(buffer.as_mut_ptr().cast()),
        &mut size,
        std::ptr::null_mut(),
    )
    .ok()?;
    let len = (size as usize / 2).min(buffer.len());
    String::from_utf16(&buffer[..len]).ok()
}

/// One numeric header, or `None` when the answer does not have it.
///
/// # Safety
/// As `header_text`.
unsafe fn header_number(request: *mut core::ffi::c_void, info: u32) -> Option<u64> {
    let mut value = 0u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    WinHttpQueryHeaders(
        request,
        info | WINHTTP_QUERY_FLAG_NUMBER64,
        PCWSTR::null(),
        Some((&mut value as *mut u64).cast()),
        &mut size,
        std::ptr::null_mut(),
    )
    .ok()?;
    Some(value)
}

fn send(req: &Request<'_>, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Response, String> {
    let mut out = Vec::new();
    let stream = transfer(req, None, true, &mut |chunk, read, total| {
        out.extend_from_slice(chunk);
        progress(read, total);
        Ok(())
    })
    .map_err(StreamError::message)?;
    Ok(Response {
        status: stream.status,
        body: out,
    })
}

/// The shared WinHTTP exchange. `any_status` reads the body for every
/// answer (JSON errors included); otherwise only a 200 response is read.
fn transfer(
    req: &Request<'_>,
    deadline: Option<Instant>,
    any_status: bool,
    on_chunk: ChunkSink<'_>,
) -> Result<Stream, StreamError> {
    let timed_out = || StreamError::Http("the download did not finish in time".into());
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(timed_out());
    }
    let agent = HSTRING::from(format!(
        "OSSI-Optimizer/{} (Windows)",
        env!("CARGO_PKG_VERSION")
    ));
    // SAFETY: every string outlives the call that receives it; handles are
    // closed by `Handle` in reverse order of opening.
    unsafe {
        let session = opened(
            WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "WinHttpOpen",
        )
        .map_err(StreamError::Http)?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)
            .map_err(|e| StreamError::Http(format!("WinHttpSetTimeouts: {e}")))?;
        let connection = opened(
            WinHttpConnect(session.0, &HSTRING::from(req.host), 443, 0),
            "WinHttpConnect",
        )
        .map_err(StreamError::Http)?;
        let request = opened(
            WinHttpOpenRequest(
                connection.0,
                &HSTRING::from(req.method),
                &HSTRING::from(req.path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_OPEN_REQUEST_FLAGS(WINHTTP_FLAG_SECURE.0),
            ),
            "WinHttpOpenRequest",
        )
        .map_err(StreamError::Http)?;
        if !req.redirects {
            WinHttpSetOption(
                Some(request.0.cast_const()),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
            )
            .map_err(|e| StreamError::Http(format!("WinHttpSetOption: {e}")))?;
        }
        let mut headers = format!("Accept: {}\r\n", req.accept);
        if req.json.is_some() {
            headers.push_str("Content-Type: application/json\r\n");
        }
        if let Some(token) = req.bearer {
            headers.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        let headers: Vec<u16> = headers.encode_utf16().collect();
        let body = req.json.unwrap_or("").as_bytes();
        WinHttpSendRequest(
            request.0,
            Some(&headers),
            (!body.is_empty()).then_some(body.as_ptr().cast()),
            body.len() as u32,
            body.len() as u32,
            0,
        )
        .map_err(|e| StreamError::Http(format!("WinHttpSendRequest: {e}")))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| StreamError::Http(format!("WinHttpReceiveResponse: {e}")))?;
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(timed_out());
        }
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|e| StreamError::Http(format!("WinHttpQueryHeaders: {e}")))?;
        let location = (300..400)
            .contains(&status)
            .then(|| header_text(request.0, WINHTTP_QUERY_LOCATION))
            .flatten();
        let total = header_number(request.0, WINHTTP_QUERY_CONTENT_LENGTH);
        if total.is_some_and(|total| total > req.limit) {
            return Err(StreamError::Http(format!(
                "the answer is larger than {} bytes",
                req.limit
            )));
        }
        let mut bytes = 0u64;
        if any_status || status == 200 {
            let mut chunk = [0u8; 8192];
            loop {
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    return Err(timed_out());
                }
                let mut read = 0u32;
                WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read,
                )
                .map_err(|e| StreamError::Http(format!("WinHttpReadData: {e}")))?;
                let read = read as usize;
                if read == 0 {
                    break;
                }
                if bytes.saturating_add(read as u64) > req.limit {
                    return Err(StreamError::Http(format!(
                        "the answer is larger than {} bytes",
                        req.limit
                    )));
                }
                bytes += read as u64;
                on_chunk(&chunk[..read], bytes, total).map_err(StreamError::Sink)?;
            }
        }
        Ok(Stream { status, location })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::{download_stream, StreamError};
    use std::time::{Duration, Instant};

    /// Reaches the real ossidev.dk; run by hand with `--ignored`.
    #[test]
    #[ignore = "network"]
    fn reaches_central_over_tls() {
        let response = super::request("GET", "/api/auth/jwks", None, None).unwrap();
        assert_eq!(response.status, 200);
        assert!(!response.body.is_empty());
    }

    #[test]
    fn a_download_past_its_deadline_does_not_reach_the_network() {
        let mut chunks = 0;
        let result = download_stream(
            "127.0.0.1",
            "/",
            "application/octet-stream",
            10,
            Instant::now() - Duration::from_secs(1),
            &mut |_, _, _| {
                chunks += 1;
                Ok(())
            },
        );
        assert!(matches!(
            result,
            Err(StreamError::Http(message)) if message.contains("did not finish in time")
        ));
        assert_eq!(chunks, 0);
    }
}
