//! Blocking HTTPS GET through Windows WinHTTP: the system proxy settings, certificate store and
//! TLS stack, with HTTPS→HTTPS redirects followed (GitHub's asset links redirect to its CDN) and
//! HTTPS→HTTP redirects refused. Call it from a background thread.
//!
//! On other platforms every request fails with an error, which callers treat like being offline.

/// One GET request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub url: &'a str,
    pub user_agent: &'a str,
    /// Extra request headers, e.g. `("Accept", "application/json")`.
    pub headers: &'a [(&'a str, &'a str)],
    /// Send/receive timeout; resolving and connecting get at most 10 s of it.
    pub timeout_ms: u32,
}

/// A small response read fully into memory.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// GETs `req.url` into memory, failing once the body grows past `max_bytes`.
pub fn get(req: &Request, max_bytes: usize) -> Result<Response, String> {
    let mut body = Vec::new();
    let status = stream(req, &mut |_, _| Ok(()), &mut |chunk| {
        if body.len() + chunk.len() > max_bytes {
            return Err(format!("the answer is larger than {} KB", max_bytes / 1024));
        }
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response { status, body })
}

/// GETs `req.url` and hands the body over chunk by chunk. `on_head(status, content_length)`
/// runs once before the body (content length 0 when unknown) and can refuse the response;
/// `on_chunk` receives the body. Returns the HTTP status.
pub fn stream(
    req: &Request,
    on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
    on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<u16, String> {
    let url = Url::parse(req.url)?;
    imp::stream(&url, req, on_head, on_chunk)
}

/// The parts of an `http(s)://host[:port]/path?query` URL that WinHTTP needs.
#[derive(Debug, PartialEq, Eq)]
pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// Path plus query, always starting with `/`.
    pub path: String,
}

impl Url {
    pub fn parse(url: &str) -> Result<Url, String> {
        let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(format!("unsupported address: {url}"));
        };
        let (authority, path) = rest.find(['/', '?']).map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
        let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() => (h, p.parse().map_err(|_| format!("invalid port in {url}"))?),
            _ => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() || host.contains('@') {
            return Err(format!("invalid host in {url}"));
        }
        Ok(Url { secure, host: host.to_string(), port, path })
    }
}

#[cfg(windows)]
mod imp {
    use super::{Request, Url};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
    use windows_sys::Win32::Networking::WinHttp::*;

    const CHUNK: usize = 32 * 1024;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Closes the WinHTTP handle when dropped.
    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from WinHTTP, is non-null and is closed exactly once.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn handle(h: *mut c_void, what: &str) -> Result<Handle, String> {
        if h.is_null() { Err(last_error(what)) } else { Ok(Handle(h)) }
    }

    fn last_error(what: &str) -> String {
        // SAFETY: reads the calling thread's last-error value.
        let e = unsafe { GetLastError() };
        match e {
            12002 => format!("{what}: the connection timed out"),
            12007 => format!("{what}: the server couldn't be found (offline?)"),
            12029 => format!("{what}: couldn't connect to the server"),
            12175 => format!("{what}: the server's security certificate couldn't be verified"),
            _ => format!("{what} failed (WinHTTP error {e})"),
        }
    }

    /// # Safety
    /// `request` must be a valid request handle whose response has been received.
    unsafe fn header_u64(request: *mut c_void, which: u32) -> Option<u64> {
        let mut size = 0u32;
        // SAFETY: the first call only asks for the buffer size.
        unsafe { WinHttpQueryHeaders(request, which, null(), null_mut(), &mut size, null_mut()) };
        // SAFETY: reads the calling thread's last-error value.
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        // SAFETY: `buf` holds at least `size` bytes.
        let ok = unsafe { WinHttpQueryHeaders(request, which, null(), buf.as_mut_ptr().cast(), &mut size, null_mut()) };
        if ok == 0 {
            return None;
        }
        String::from_utf16_lossy(&buf[..size as usize / 2]).trim().parse().ok()
    }

    pub fn stream(
        url: &Url,
        req: &Request,
        on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, String> {
        let agent = wide(req.user_agent);
        let host = wide(&url.host);
        let verb = wide("GET");
        let path = wide(&url.path);
        let mut header_text = String::new();
        for (name, value) in req.headers {
            if [name, value].iter().any(|s| s.contains(['\r', '\n'])) {
                return Err("invalid request header".into());
            }
            header_text.push_str(&format!("{name}: {value}\r\n"));
        }
        let headers = wide(&header_text);
        let timeout = req.timeout_ms.min(i32::MAX as u32) as i32;
        let connect_timeout = timeout.min(10_000);

        // SAFETY: every pointer passed below points to a live NUL-terminated UTF-16 string or
        // buffer owned by this function, and every handle is used only while its owner lives.
        unsafe {
            let session = handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0), "opening HTTPS")?;
            WinHttpSetTimeouts(session.0, connect_timeout, connect_timeout, timeout, timeout);
            let connect = handle(WinHttpConnect(session.0, host.as_ptr(), url.port, 0), "connecting")?;
            let flags = if url.secure { WINHTTP_FLAG_SECURE } else { 0 };
            let request =
                handle(WinHttpOpenRequest(connect.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), flags), "sending the request")?;
            let policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
            WinHttpSetOption(request.0, WINHTTP_OPTION_REDIRECT_POLICY, (&policy as *const u32).cast(), 4);

            let (hp, hl) = if header_text.is_empty() { (null(), 0) } else { (headers.as_ptr(), u32::MAX) };
            if WinHttpSendRequest(request.0, hp, hl, null(), 0, 0, 0) == 0 {
                return Err(last_error("sending the request"));
            }
            if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
                return Err(last_error("waiting for the answer"));
            }
            let mut status = 0u32;
            let mut size = 4u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            );
            let status = status as u16;
            on_head(status, header_u64(request.0, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0))?;

            let mut buf = vec![0u8; CHUNK];
            loop {
                let mut read = 0u32;
                if WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0 {
                    return Err(last_error("reading the answer"));
                }
                if read == 0 {
                    return Ok(status);
                }
                on_chunk(&buf[..read as usize])?;
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Request, Url};

    pub fn stream(
        _url: &Url,
        _req: &Request,
        _on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
        _on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, String> {
        Err("online features need Windows (WinHTTP) for now".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let u = Url::parse("https://api.github.com/repos/a/b/releases/latest").unwrap();
        assert_eq!((u.secure, u.host.as_str(), u.port, u.path.as_str()), (true, "api.github.com", 443, "/repos/a/b/releases/latest"));
        let u = Url::parse("http://localhost:8080?x=1").unwrap();
        assert_eq!((u.secure, u.host.as_str(), u.port, u.path.as_str()), (false, "localhost", 8080, "/?x=1"));
        assert_eq!(Url::parse("https://askit.fun").unwrap().path, "/");
        assert!(Url::parse("ftp://x").is_err());
        assert!(Url::parse("https://").is_err());
        assert!(Url::parse("https://host:port/").is_err());
        assert!(Url::parse("https://user@evil.example/").is_err());
    }
}
