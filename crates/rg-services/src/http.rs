//! Blocking HTTPS GET through the operating system, so no HTTP or TLS crate is compiled in:
//!
//! - **Windows:** WinHTTP, with the system proxy settings, certificate store and TLS stack.
//! - **Linux and other Unix systems:** the system's `curl` program (installed almost everywhere),
//!   with the system certificate store and the usual `https_proxy` / `no_proxy` variables.
//!   Without curl every request fails with a message saying so.
//!
//! Both follow HTTPS→HTTPS redirects (GitHub's asset links redirect to its CDN) and refuse
//! HTTPS→HTTP ones. Call them from a background thread.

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

/// Signature of a custom blocking streaming transport (used on Android to call
/// `java.net.HttpURLConnection` via JNI without pulling JNI into `rg-services`).
pub type StreamFn =
    fn(&Url, &Request, &mut dyn FnMut(u16, u64) -> Result<(), String>, &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<u16, String>;

static CUSTOM_STREAM: std::sync::OnceLock<StreamFn> = std::sync::OnceLock::new();

/// Installs a platform-provided HTTPS streaming transport (called once at Android startup).
pub fn set_custom_stream(f: StreamFn) {
    let _ = CUSTOM_STREAM.set(f);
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
    if let Some(f) = CUSTOM_STREAM.get() {
        return f(&url, req, on_head, on_chunk);
    }
    imp::stream(&url, req, on_head, on_chunk)
}

/// The parts of an `http(s)://host[:port]/path?query` URL that WinHTTP needs (and the checks
/// every backend relies on: only `http`/`https`, a host without credentials).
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

#[cfg(all(not(windows), not(target_os = "android")))]
mod imp {
    use super::curl::{self, Head};
    use super::{Request, Url};
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Command, Stdio};

    pub fn stream(
        url: &Url,
        req: &Request,
        on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, String> {
        let args = curl::args(req, url.secure)?;
        let mut child = Command::new("curl")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| curl::spawn_error(&e))?;
        let stdout = child.stdout.take().ok_or("couldn't read curl's output")?;
        let mut reader = BufReader::with_capacity(32 * 1024, stdout);
        let pumped = pump(&mut reader, on_head, on_chunk);
        if pumped.is_err() {
            // refused or cancelled: stop the transfer now
            let _ = child.kill();
        }
        drop(reader);
        let mut stderr = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut stderr);
        }
        let exit = child.wait().map_err(|e| format!("curl: {e}"))?;
        let status = pumped?;
        match (exit.code(), status) {
            (Some(0), Some(status)) => Ok(status),
            (Some(0), None) => Err("the server sent no answer".into()),
            (code, _) => Err(curl::exit_error(code, &stderr)),
        }
    }

    /// Headers, then the body. `Ok(None)` when curl stopped before the final headers.
    fn pump(
        reader: &mut impl BufRead,
        on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<Option<u16>, String> {
        let Some(Head { status, content_length }) = curl::read_head(reader)? else { return Ok(None) };
        on_head(status, content_length)?;
        loop {
            let chunk = reader.fill_buf().map_err(|e| format!("reading the answer: {e}"))?;
            if chunk.is_empty() {
                return Ok(Some(status));
            }
            let n = chunk.len();
            on_chunk(chunk)?;
            reader.consume(n);
        }
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::{Request, Url};

    pub fn stream(
        _url: &Url,
        _req: &Request,
        _on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
        _on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, String> {
        Err("Android HTTP bridge is not initialized".into())
    }
}

/// Driving the `curl` program: its command line, the response headers it prints before the
/// body (`--dump-header -`), and its exit codes. Pure functions, tested on every platform.
#[cfg(any(all(not(windows), not(target_os = "android")), test))]
mod curl {
    use super::Request;
    use std::io::BufRead;

    /// More header bytes than any real server sends: something is wrong.
    const MAX_HEAD_BYTES: usize = 256 * 1024;

    /// The final response's status line and length (0 when unknown).
    #[derive(Debug, PartialEq, Eq)]
    pub struct Head {
        pub status: u16,
        pub content_length: u64,
    }

    /// curl's arguments for `req`. `--disable` (first, as curl requires) ignores `~/.curlrc`, so
    /// a user's config can't change what is printed. Only HTTPS is allowed, also after a
    /// redirect; a plain `http://` address (local tests) may redirect to either.
    pub fn args(req: &Request, secure: bool) -> Result<Vec<String>, String> {
        let timeout_s = req.timeout_ms.div_ceil(1000).max(1);
        let connect_s = timeout_s.min(10);
        let (proto, proto_redir) = if secure { ("=https", "=https") } else { ("=http,https", "=http,https") };
        let mut a: Vec<String> = [
            "--disable",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "10",
            "--suppress-connect-headers",
            "--dump-header",
            "-",
            "--proto",
            proto,
            "--proto-redir",
            proto_redir,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        a.extend(["--connect-timeout".into(), connect_s.to_string()]);
        // like WinHTTP's receive timeout: give up when nothing arrives for this long, however
        // long a large download takes overall
        a.extend(["--speed-limit".into(), "1".into(), "--speed-time".into(), timeout_s.to_string()]);
        a.extend(["--user-agent".into(), req.user_agent.to_string()]);
        for (name, value) in req.headers {
            if [name, value].iter().any(|s| s.contains(['\r', '\n', '\0'])) || name.contains(':') {
                return Err("invalid request header".into());
            }
            a.extend(["--header".into(), format!("{name}: {value}")]);
        }
        if req.url.contains(['\0', '\r', '\n']) {
            return Err("invalid address".into());
        }
        a.extend(["--url".into(), req.url.to_string()]);
        Ok(a)
    }

    /// Reads the header blocks curl prints and returns the final one: interim `1xx` answers
    /// and redirects that curl follows come first, each in its own block. `None` when the
    /// output ends first (curl failed; its exit code says why).
    pub fn read_head(r: &mut impl BufRead) -> Result<Option<Head>, String> {
        let mut total = 0usize;
        loop {
            let mut status = None;
            let mut content_length = 0u64;
            let mut location = false;
            loop {
                let mut line = String::new();
                let n = r.read_line(&mut line).map_err(|e| format!("reading the answer: {e}"))?;
                if n == 0 {
                    return Ok(None);
                }
                total += n;
                if total > MAX_HEAD_BYTES {
                    return Err("the server's answer has oversized headers".into());
                }
                let line = line.trim_end_matches(['\r', '\n']);
                if line.is_empty() {
                    if status.is_some() {
                        break;
                    }
                    continue;
                }
                if status.is_none() {
                    // "HTTP/1.1 200 OK", "HTTP/2 302"
                    let code = line
                        .strip_prefix("HTTP/")
                        .and_then(|rest| rest.split_whitespace().nth(1))
                        .and_then(|c| c.parse::<u16>().ok())
                        .ok_or_else(|| format!("unexpected answer: {}", line.chars().take(60).collect::<String>()))?;
                    status = Some(code);
                } else if let Some((name, value)) = line.split_once(':') {
                    let name = name.trim();
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = value.trim().parse().unwrap_or(0);
                    } else if name.eq_ignore_ascii_case("location") {
                        location = !value.trim().is_empty();
                    }
                }
            }
            let status = status.unwrap_or(0);
            let interim = (100..200).contains(&status) && status != 101;
            let followed = (300..400).contains(&status) && location;
            if !interim && !followed {
                return Ok(Some(Head { status, content_length }));
            }
        }
    }

    pub fn spawn_error(e: &std::io::Error) -> String {
        if e.kind() == std::io::ErrorKind::NotFound {
            "this needs the curl program, which isn't installed (install the \"curl\" package)".into()
        } else {
            format!("couldn't start curl: {e}")
        }
    }

    /// A plain-words message for curl's exit code (see `man curl`, EXIT CODES).
    pub fn exit_error(code: Option<i32>, stderr: &str) -> String {
        let detail = stderr.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
        let plain = match code {
            Some(1) => "the server redirected to an address that isn't secure (HTTPS), so it was refused",
            Some(5) => "the proxy server couldn't be found",
            Some(6) => "the server couldn't be found (offline?)",
            Some(7) => "couldn't connect to the server",
            Some(18) | Some(56) => "the connection broke off before the answer was complete",
            Some(28) => "the connection timed out",
            Some(35) => "the secure connection couldn't be set up",
            Some(47) => "the server redirected too many times",
            Some(51) | Some(58) | Some(60) | Some(77) | Some(83) | Some(90) | Some(91) => {
                "the server's security certificate couldn't be verified"
            }
            Some(_) | None => "",
        };
        match (plain.is_empty(), code) {
            (false, _) => plain.to_string(),
            (true, Some(c)) if detail.is_empty() => format!("curl failed (exit code {c})"),
            (true, Some(c)) => format!("curl failed (exit code {c}: {detail})"),
            (true, None) => "curl was stopped".to_string(),
        }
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

    fn req<'a>(url: &'a str, headers: &'a [(&'a str, &'a str)]) -> Request<'a> {
        Request { url, user_agent: "RustGuitar/9 (+x)", headers, timeout_ms: 60_000 }
    }

    #[test]
    fn curl_arguments() {
        let a = curl::args(&req("https://api.github.com/x", &[("Accept", "application/json")]), true).unwrap();
        assert_eq!(a[0], "--disable", "~/.curlrc must be ignored, and curl only honours this first");
        let pair = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].as_str());
        assert_eq!(pair("--proto"), Some("=https"));
        assert_eq!(pair("--proto-redir"), Some("=https"), "no redirect from HTTPS to plain HTTP");
        assert_eq!(pair("--speed-time"), Some("60"));
        assert_eq!(pair("--connect-timeout"), Some("10"));
        assert_eq!(pair("--header"), Some("Accept: application/json"));
        assert_eq!(pair("--user-agent"), Some("RustGuitar/9 (+x)"));
        assert_eq!(a.last().map(String::as_str), Some("https://api.github.com/x"));
        assert_eq!(a[a.len() - 2], "--url", "the address is never read as an option");
        assert!(curl::args(&req("https://x/", &[("A", "b\r\nEvil: 1")]), true).is_err());
        let short = Request { timeout_ms: 1500, ..req("http://localhost:1/", &[]) };
        let a = curl::args(&short, false).unwrap();
        assert!(a.windows(2).any(|w| w[0] == "--speed-time" && w[1] == "2"));
        assert!(a.windows(2).any(|w| w[0] == "--proto" && w[1] == "=http,https"));
    }

    fn head(text: &str) -> Option<curl::Head> {
        curl::read_head(&mut std::io::Cursor::new(text.as_bytes())).unwrap()
    }

    #[test]
    fn curl_headers_skip_redirects_and_interim_answers() {
        let text = "HTTP/1.1 302 Found\r\nLocation: https://cdn.example/a\r\nContent-Length: 5\r\n\r\n\
                    HTTP/1.1 100 Continue\r\n\r\n\
                    HTTP/2 200 \r\ncontent-length: 1234\r\ncontent-type: x\r\n\r\nBODY";
        let mut cursor = std::io::Cursor::new(text.as_bytes());
        let h = curl::read_head(&mut cursor).unwrap().unwrap();
        assert_eq!(h, curl::Head { status: 200, content_length: 1234 });
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut cursor, &mut rest).unwrap();
        assert_eq!(rest, "BODY", "the body starts right after the final headers");
        // a 404 is an answer, not a failure; unknown length is 0
        assert_eq!(head("HTTP/1.1 404 Not Found\n\n"), Some(curl::Head { status: 404, content_length: 0 }));
        // a redirect curl did not follow (no Location) is the answer
        assert_eq!(head("HTTP/1.1 304 Not Modified\r\n\r\n"), Some(curl::Head { status: 304, content_length: 0 }));
        // curl gave up mid-way (too many redirects, refused redirect): no final head
        assert_eq!(head("HTTP/1.1 301 Moved\r\nLocation: http://insecure/\r\n\r\n"), None);
        assert_eq!(head(""), None);
        assert!(curl::read_head(&mut std::io::Cursor::new(b"<html>".as_slice())).is_err());
    }

    #[test]
    fn curl_errors_in_plain_words() {
        assert_eq!(curl::exit_error(Some(6), "curl: (6) Could not resolve host: x"), "the server couldn't be found (offline?)");
        assert_eq!(curl::exit_error(Some(60), ""), "the server's security certificate couldn't be verified");
        assert_eq!(curl::exit_error(Some(99), "curl: (99) odd\n"), "curl failed (exit code 99: curl: (99) odd)");
        let missing = curl::spawn_error(&std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(missing.contains("curl") && missing.contains("install"));
    }
}
