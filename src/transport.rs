//! Synchronous WinHTTP. Run only on a background worker.
use super::{Permit, Protocol, Purpose, Session, Target};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;
const NETWORK: &str = "HTTPS 请求失败，请检查网络和服务地址";
const TIMEOUT: &str = "请求超时，已发送的请求可能计费，请确认后再重试";
const LIMIT: Duration = Duration::from_secs(60);
fn remaining(elapsed: Duration) -> Result<i32> {
    // Zero disables a WinHTTP timeout. Reject sub-millisecond budgets instead.
    let ms = LIMIT.saturating_sub(elapsed).as_millis() as i32;
    (ms > 0).then_some(ms).ok_or(TIMEOUT)
}
fn limit_wait(req: &Handle, start: Instant) -> Result<()> {
    let ms = remaining(start.elapsed())?;
    // SAFETY: the caller owns a live synchronous request handle.
    unsafe {
        checked(WinHttpSetTimeouts(
            req.0,
            ms.min(5000),
            ms.min(5000),
            ms.min(10000),
            ms.min(30000),
        ))
    }
}
type Result<T> = std::result::Result<T, &'static str>;
struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only non-null handles returned by WinHTTP are owned here.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn checked(ok: i32) -> Result<()> {
    if ok != 0 {
        return Ok(());
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(code) if code as u32 == ERROR_WINHTTP_TIMEOUT => Err(TIMEOUT),
        _ => Err(NETWORK),
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn headers(p: Protocol, key: &str) -> String {
    let auth = match p {
        Protocol::OpenAi => format!("Authorization: Bearer {key}"),
        Protocol::Claude => format!("anthropic-version: 2023-06-01\r\nx-api-key: {key}"),
    };
    format!("Content-Type: application/json\r\n{auth}\r\n")
}
fn status(code: u32) -> Result<()> {
    match code {
        200 => Ok(()),
        300..=399 => Err("服务要求重定向，已停止发送"),
        401 | 403 => Err("服务拒绝授权，请检查密钥及模型权限"),
        408 | 504 => Err(TIMEOUT),
        429 => Err("服务限流或额度不足"),
        500..=599 => Err("服务暂时不可用，已发送的请求可能计费，请稍后再试"),
        _ => Err("服务请求失败，请检查协议、模型及服务地址"),
    }
}
impl super::PendingService {
    /// Only call on a worker after explicit user consent to the displayed destination.
    pub fn test_connection(self) -> Result<super::TestedService> {
        self.check(post)
    }
}
impl Session {
    pub fn request(&self, permit: Permit, purpose: Purpose, prompt: &str) -> Result<String> {
        let (target, key) = self
            .redeem(permit, purpose)
            .ok_or("授权已失效，请重新确认")?;
        if prompt.trim().is_empty() || prompt.len() > 65536 {
            return Err("请求内容为空或过长");
        }
        post(target, key, prompt)
    }
}
fn request_flags(_url: &url::Url) -> u32 {
    // Only unit tests construct a plaintext loopback fixture; production always uses TLS.
    #[cfg(test)]
    if _url.scheme() == "http" && _url.host_str() == Some("127.0.0.1") {
        return WINHTTP_FLAG_ESCAPE_DISABLE;
    }
    WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE
}
fn post(t: &Target, key: &str, prompt: &str) -> Result<String> {
    let url = &t.endpoint;
    let host = wide(url.host_str().ok_or(NETWORK)?);
    let path = wide(url.path());
    let body = t.protocol.request_body(&t.model, prompt);
    let len = u32::try_from(body.len()).map_err(|_| NETWORK)?;
    let h = wide(&headers(t.protocol, key));
    let start = Instant::now();
    // SAFETY: synchronous calls, all strings terminated, buffers live through receive.
    // Handles are checked before use and dropped request-first. No certificate overrides.
    unsafe {
        let raw = WinHttpOpen(
            wide("ExpensesTrack").as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        );
        if raw.is_null() {
            return Err(NETWORK);
        }
        let session = Handle(raw);
        checked(WinHttpSetTimeouts(session.0, 5000, 5000, 10000, 30000))?;
        let raw = WinHttpConnect(session.0, host.as_ptr(), url.port().unwrap_or(443), 0);
        if raw.is_null() {
            return Err(NETWORK);
        }
        let conn = Handle(raw);
        let raw = WinHttpOpenRequest(
            conn.0,
            wide("POST").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            request_flags(url),
        );
        if raw.is_null() {
            return Err(NETWORK);
        }
        let req = Handle(raw);
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        checked(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disabled as *const u32).cast(),
            4,
        ))?;
        limit_wait(&req, start)?;
        checked(WinHttpSendRequest(
            req.0,
            h.as_ptr(),
            u32::MAX,
            body.as_ptr().cast(),
            len,
            len,
            0,
        ))?;
        limit_wait(&req, start)?;
        checked(WinHttpReceiveResponse(req.0, null_mut()))?;
        remaining(start.elapsed())?;
        let mut code = 0u32;
        let mut size = 4;
        checked(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut code as *mut u32).cast(),
            &mut size,
            null_mut(),
        ))?;
        status(code)?;
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            limit_wait(&req, start)?;
            let mut n = 0;
            checked(WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
            ))?;
            remaining(start.elapsed())?;
            if n == 0 {
                break;
            }
            if bytes.len() + n as usize > crate::ai::Protocol::MAX_RESPONSE_BYTES {
                return Err("服务响应过大");
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
        t.protocol.response_text(&bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn total_budget_never_turns_into_an_infinite_wait() {
        assert_eq!(remaining(Duration::ZERO), Ok(60000));
        assert_eq!(remaining(Duration::from_millis(59999)), Ok(1));
        for elapsed in [
            LIMIT - Duration::from_micros(1),
            LIMIT,
            LIMIT + Duration::from_secs(1),
        ] {
            assert_eq!(remaining(elapsed), Err(TIMEOUT));
        }
        for code in [408, 504] {
            assert_eq!(status(code), Err(TIMEOUT));
        }
        assert_ne!(status(503), status(429));
        assert_ne!(status(503), status(400));
    }
    #[test]
    fn transport_headers_and_status() {
        let a = headers(Protocol::OpenAi, "fixture");
        let c = headers(Protocol::Claude, "fixture");
        assert!(a.contains("Bearer fixture") && !a.contains("x-api-key"));
        assert!(c.contains("x-api-key: fixture") && !c.contains("Bearer"));
        for code in [204, 301, 307, 401, 403, 429, 500] {
            assert!(status(code).is_err())
        }
        assert!(status(200).is_ok());
    }
    #[test]
    fn winhttp_loopback_rejects_redirect_and_redacts_errors() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let sink = TcpListener::bind("127.0.0.1:0").unwrap();
        sink.set_nonblocking(true).unwrap();
        let location = format!(
            "http://localhost:{}/other",
            sink.local_addr().unwrap().port()
        );
        for protocol in [Protocol::OpenAi, Protocol::Claude] {
            let limit = Protocol::MAX_RESPONSE_BYTES;
            for (code, size) in [
                (307, 0),
                (401, 0),
                (429, 0),
                (504, 0),
                (200, 0),
                (200, limit),
                (200, limit + 1),
            ] {
                let server = TcpListener::bind("127.0.0.1:0").unwrap();
                server.set_nonblocking(true).unwrap();
                let mut target =
                    Target::new(protocol, "https://example.invalid", "test-model").unwrap();
                target.endpoint = format!("http://{}/fixture", server.local_addr().unwrap())
                    .parse()
                    .unwrap();
                let mut payload = if size == 0 {
                    "fixture-key".to_owned()
                } else {
                    let valid = match protocol {
                        Protocol::OpenAi => {
                            r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ok"}}]}"#
                        }
                        Protocol::Claude => {
                            r#"{"type":"message","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"ok"}]}"#
                        }
                    };
                    valid.to_owned()
                };
                if size != 0 {
                    payload.push_str(&" ".repeat(size - payload.len()));
                }
                let response = format!(
                    "HTTP/1.1 {code} Test\r\nLocation: {location}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let peer = std::thread::spawn(move || {
                    let start = Instant::now();
                    let mut stream = loop {
                        match server.accept() {
                            Ok((s, _)) => break s,
                            Err(e)
                                if e.kind() == std::io::ErrorKind::WouldBlock
                                    && start.elapsed() < Duration::from_secs(5) =>
                            {
                                std::thread::yield_now()
                            }
                            Err(e) => panic!("{e}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    let mut bytes = Vec::new();
                    let mut buf = [0; 2048];
                    loop {
                        let n = stream.read(&mut buf).unwrap();
                        assert!(n > 0 && bytes.len() < 16384);
                        bytes.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&bytes);
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let length = head
                                .lines()
                                .find_map(|line| {
                                    line.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap())
                                })
                                .unwrap();
                            if body.len() >= length {
                                assert!(
                                    head.contains("fixture-key") && body.contains("fixture-prompt")
                                );
                                break;
                            }
                        }
                    }
                    stream.write_all(response.as_bytes()).unwrap();
                });
                let mut session = Session::default();
                session
                    .enable(target.clone(), "fixture-key".into())
                    .unwrap();
                let permit = session.authorize(&target, Purpose::Draft).unwrap();
                let result = session.request(permit, Purpose::Draft, "fixture-prompt");
                peer.join().unwrap();
                if size != 0 {
                    let expected = if size == limit {
                        Ok("ok".to_owned())
                    } else {
                        Err("服务响应过大")
                    };
                    assert_eq!(protocol.response_text(payload.as_bytes()), expected);
                    assert_eq!(result, expected);
                    continue;
                }
                let expected = if code == 200 {
                    protocol.response_text(b"fixture-key").unwrap_err()
                } else {
                    status(code).unwrap_err()
                };
                assert_eq!(result, Err(expected));
                assert!(!expected.contains("fixture"));
                assert_eq!(
                    sink.accept().unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
            }
        }
    }
    #[test]
    #[ignore = "实际等待 WinHTTP 的 30 秒响应超时"]
    fn winhttp_silent_peer_times_out_without_retry() {
        use std::{io::Read, net::TcpListener, sync::mpsc};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut target =
            Target::new(Protocol::OpenAi, "https://example.invalid", "fixture").unwrap();
        target.endpoint = format!("http://{}/fixture", server.local_addr().unwrap())
            .parse()
            .unwrap();
        let (done, release) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut buf = [0; 2048];
            let mut request = Vec::new();
            while !String::from_utf8_lossy(&request).contains("silent-fixture") {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0 && request.len() < 16384);
                request.extend_from_slice(&buf[..n]);
            }
            // Hold the socket open without sending headers or a status code.
            release.recv_timeout(Duration::from_secs(65)).unwrap();
            server.set_nonblocking(true).unwrap();
            assert_eq!(
                server.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
        let start = Instant::now();
        let result = post(&target, "test-only", "silent-fixture");
        let elapsed = start.elapsed();
        done.send(()).unwrap();
        peer.join().unwrap();
        eprintln!("silent peer elapsed: {elapsed:?}");
        assert_eq!(result, Err(TIMEOUT));
        assert!((Duration::from_secs(25)..Duration::from_secs(45)).contains(&elapsed));
    }
    #[test]
    fn revoked_request_stops_before_network() {
        let mut s = Session::default();
        let t = || Target::new(Protocol::Claude, "https://example.invalid", "m").unwrap();
        s.enable(t(), "fixture".into()).unwrap();
        let permit = s.authorize(&t(), Purpose::Draft).unwrap();
        s.clear();
        assert_eq!(
            s.request(permit, Purpose::Draft, "x"),
            Err("授权已失效，请重新确认")
        );
    }
}
