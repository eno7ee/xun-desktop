use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct ControlPlane {
    addr: String,
    token: Option<String>,
    timeout: Duration,
}

impl fmt::Debug for ControlPlane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlPlane")
            .field("addr", &self.addr)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StatEntry {
    pub name: String,
    pub value: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SysStats {
    pub uptime_secs: u64,
    pub mem_alloc_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    NotReady,
    Unreachable,
}

#[derive(Debug)]
pub enum ControlPlaneError {
    Unreachable(std::io::Error),
    Unauthorized,
    BadResponse(String),
    Http { status: u16, body: String },
}

impl fmt::Display for ControlPlaneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(e) => write!(f, "控制面不可达: {e}"),
            Self::Unauthorized => write!(f, "控制面拒绝访问 (401)：token 缺失或不匹配"),
            Self::BadResponse(detail) => write!(f, "控制面响应不符合契约: {detail}"),
            Self::Http { status, body } => write!(f, "控制面返回 {status}: {body}"),
        }
    }
}

impl std::error::Error for ControlPlaneError {}

impl ControlPlane {
    pub fn new(addr: impl Into<String>, token: Option<String>) -> Self {
        Self {
            addr: addr.into(),
            token,
            timeout: REQUEST_TIMEOUT,
        }
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn ready(&self) -> Readiness {
        match self.get("/readyz", false) {
            Ok(resp) if resp.status == 200 => Readiness::Ready,
            Ok(resp) if resp.status == 503 => Readiness::NotReady,
            _ => Readiness::Unreachable,
        }
    }

    pub fn stat(&self, name: &str, reset: bool) -> Result<Option<StatEntry>, ControlPlaneError> {
        let path = format!(
            "/stats?name={}&reset={}",
            percent_encode(name),
            u8::from(reset)
        );
        let resp = self.get_with_auth(&path)?;
        if resp.status == 404 {
            return Ok(None);
        }
        let resp = expect_2xx(resp)?;
        #[derive(Deserialize)]
        struct Wire {
            stat: StatEntry,
        }
        let wire: Wire = parse_json(resp, "/stats")?;
        Ok(Some(wire.stat))
    }

    pub fn stats_query(
        &self,
        pattern: &str,
        reset: bool,
    ) -> Result<Vec<StatEntry>, ControlPlaneError> {
        let path = format!(
            "/stats/query?pattern={}&reset={}",
            percent_encode(pattern),
            u8::from(reset)
        );
        let resp = expect_2xx(self.get_with_auth(&path)?)?;
        #[derive(Deserialize)]
        struct Wire {
            stats: Vec<StatEntry>,
        }
        let wire: Wire = parse_json(resp, "/stats/query")?;
        Ok(wire.stats)
    }

    pub fn sysstats(&self) -> Result<SysStats, ControlPlaneError> {
        let resp = expect_2xx(self.get_with_auth("/sysstats")?)?;
        #[derive(Deserialize)]
        struct Wire {
            uptime: u64,
            mem_alloc_bytes: u64,
        }
        let wire: Wire = parse_json(resp, "/sysstats")?;
        Ok(SysStats {
            uptime_secs: wire.uptime,
            mem_alloc_bytes: wire.mem_alloc_bytes,
        })
    }

    fn get_with_auth(&self, path_and_query: &str) -> Result<Response, ControlPlaneError> {
        let resp = self.get(path_and_query, true)?;
        match resp.status {
            401 => Err(ControlPlaneError::Unauthorized),
            _ => Ok(resp),
        }
    }

    fn get(&self, path_and_query: &str, with_auth: bool) -> Result<Response, ControlPlaneError> {
        let mut request = format!(
            "GET {path_and_query} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            self.addr
        );
        if with_auth && let Some(token) = &self.token {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");

        let raw = self
            .exchange(request.as_bytes())
            .map_err(ControlPlaneError::Unreachable)?;
        parse_http_response(&raw)
    }

    fn exchange(&self, mut request: &[u8]) -> io::Result<Vec<u8>> {
        if cfg!(all(target_family = "wasm", target_os = "unknown")) {
            return Err(ErrorKind::Unsupported.into());
        }
        let started = Instant::now();
        let remaining = || {
            self.timeout
                .checked_sub(started.elapsed())
                .filter(|duration| !duration.is_zero())
                .ok_or_else(|| io::Error::from(ErrorKind::TimedOut))
        };
        let addr = self
            .addr
            .parse::<SocketAddr>()
            .map_err(|_| io::Error::from(ErrorKind::InvalidInput))?;
        let mut stream = TcpStream::connect_timeout(&addr, remaining()?)?;
        while !request.is_empty() {
            stream.set_write_timeout(Some(remaining()?))?;
            match stream.write(request) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => request = &request[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        let mut raw = Vec::new();
        let mut buf = [0; 8192];
        loop {
            stream.set_read_timeout(Some(remaining()?))?;
            match stream.read(&mut buf) {
                Ok(0) => {
                    remaining()?;
                    return Ok(raw);
                }
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

fn expect_2xx(resp: Response) -> Result<Response, ControlPlaneError> {
    if (200..300).contains(&resp.status) {
        Ok(resp)
    } else {
        Err(ControlPlaneError::Http {
            status: resp.status,
            body: resp.body,
        })
    }
}

fn parse_json<T: DeserializeOwned>(resp: Response, path: &str) -> Result<T, ControlPlaneError> {
    serde_json::from_str(&resp.body)
        .map_err(|e| ControlPlaneError::BadResponse(format!("{path} body: {e}")))
}

fn parse_http_response(raw: &[u8]) -> Result<Response, ControlPlaneError> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| ControlPlaneError::BadResponse("响应不是合法 UTF-8".into()))?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| ControlPlaneError::BadResponse("缺少头部/主体分隔".into()))?;
    let status_line = head
        .lines()
        .next()
        .ok_or_else(|| ControlPlaneError::BadResponse("缺少状态行".into()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| ControlPlaneError::BadResponse(format!("状态行不可解析: {status_line}")))?;
    Ok(Response {
        status,
        body: body.to_string(),
    })
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn percent_encode_keeps_unreserved_and_escapes_rest() {
        assert_eq!(percent_encode("abcXYZ019-_.~"), "abcXYZ019-_.~");
        assert_eq!(
            percent_encode("inbound>>>socks-in>>>traffic>>>uplink"),
            "inbound%3E%3E%3Esocks-in%3E%3E%3Etraffic%3E%3E%3Euplink"
        );
        assert_eq!(percent_encode("a+b %c"), "a%2Bb%20%25c");
        assert_eq!(percent_encode(""), "");
        assert_eq!(percent_encode("统计"), "%E7%BB%9F%E8%AE%A1");
    }

    #[test]
    fn control_plane_debug_masks_token() {
        let client = ControlPlane::new("127.0.0.1:19527", Some("sekrit-token".into()));
        let text = format!("{client:?}");
        assert!(!text.contains("sekrit-token"), "{text}");
        assert!(text.contains(r#"Some("***")"#), "{text}");
        let no_token = ControlPlane::new("127.0.0.1:19527", None);
        assert!(
            format!("{no_token:?}").contains("token: None"),
            "{no_token:?}"
        );
    }

    #[test]
    fn parses_status_and_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"stat\":null}";
        let resp = parse_http_response(raw).expect("should parse");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "{\"stat\":null}");
    }

    #[test]
    fn rejects_garbage_responses() {
        assert!(matches!(
            parse_http_response(b"not http at all"),
            Err(ControlPlaneError::BadResponse(_))
        ));
        assert!(matches!(
            parse_http_response(b"HTTP/1.1 abc Nope\r\n\r\n"),
            Err(ControlPlaneError::BadResponse(_))
        ));
        assert!(matches!(
            parse_http_response(&[0xFF, 0xFE]),
            Err(ControlPlaneError::BadResponse(_))
        ));
    }

    #[test]
    fn stat_parses_wire_shape_and_sends_bearer() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut request_line = String::new();
            let mut auth_header = String::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    break;
                }
                if request_line.is_empty() {
                    request_line = line;
                } else if line.to_ascii_lowercase().starts_with("authorization:") {
                    auth_header = line;
                }
            }
            assert_eq!(
                request_line,
                "GET /stats?name=inbound%3E%3E%3Es-in%3E%3E%3Etraffic%3E%3E%3Euplink&reset=1 HTTP/1.1"
            );
            assert_eq!(auth_header, "Authorization: Bearer sekrit");
            let body = "{\"stat\":{\"name\":\"n\",\"value\":42}}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            use std::io::Write;
            stream.write_all(response.as_bytes()).expect("write");
        });

        let client = ControlPlane::new(addr, Some("sekrit".into()));
        let entry = client
            .stat("inbound>>>s-in>>>traffic>>>uplink", true)
            .expect("stat");
        assert_eq!(
            entry,
            Some(StatEntry {
                name: "n".into(),
                value: 42,
            })
        );
        server.join().expect("mock server panicked");
    }

    #[test]
    fn unauthorized_maps_to_error_variant() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut auth_header = String::new();
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    break;
                }
                if line.to_ascii_lowercase().starts_with("authorization:") {
                    auth_header = line;
                }
            }
            assert_eq!(auth_header, "Authorization: Bearer tok-1");
            let body = "{\"error\":\"unauthorized\"}";
            let response = format!(
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            use std::io::Write;
            stream.write_all(response.as_bytes()).expect("write");
        });

        let client = ControlPlane::new(addr, Some("tok-1".into()));
        let err = client.sysstats().expect_err("401 must map to Unauthorized");
        assert!(matches!(err, ControlPlaneError::Unauthorized));
        server.join().expect("mock server panicked");
    }

    #[test]
    fn unreachable_when_no_server() {
        let client = ControlPlane::new("127.0.0.1:1", None);
        assert_eq!(client.ready(), Readiness::Unreachable);
    }

    #[test]
    fn server_error_maps_to_http_error_not_unauthorized() {
        let (addr, server) = mock_once(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        let client = ControlPlane::new(addr, None);
        let err = client.sysstats().expect_err("500 must map to Http");
        assert!(
            matches!(err, ControlPlaneError::Http { status: 500, .. }),
            "{err:?}"
        );
        server.join().expect("mock server panicked");
    }

    #[test]
    fn stat_missing_maps_to_none() {
        let (addr, server) =
            mock_once("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let client = ControlPlane::new(addr, None);
        assert_eq!(client.stat("ghost", false).expect("404 -> None"), None);
        server.join().expect("mock server panicked");
    }

    #[test]
    fn stats_query_parses_list_shape() {
        let body = "{\"stats\":[{\"name\":\"a\",\"value\":1},{\"name\":\"b\",\"value\":2}]}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (addr, server) = mock_once(&response);
        let client = ControlPlane::new(addr, None);
        let entries = client.stats_query(".*", false).expect("query");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].value, 2);
        server.join().expect("mock server panicked");
    }

    #[test]
    fn sysstats_parses_uptime_and_mem() {
        let body = "{\"uptime\":7,\"mem_alloc_bytes\":1048576}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (addr, server) = mock_once(&response);
        let client = ControlPlane::new(addr, None);
        let stats = client.sysstats().expect("sysstats");
        assert_eq!(stats.uptime_secs, 7);
        assert_eq!(stats.mem_alloc_bytes, 1_048_576);
        server.join().expect("mock server panicked");
    }

    #[test]
    fn zero_budget_expires_before_connect() {
        let client = ControlPlane::new("127.0.0.1:1", None).with_timeout(Duration::ZERO);
        assert!(matches!(
            client.sysstats(),
            Err(ControlPlaneError::Unreachable(e)) if e.kind() == ErrorKind::TimedOut
        ));
    }

    #[test]
    fn slow_first_byte_respects_custom_timeout() {
        let (addr, server) = serve_once(|mut stream| {
            thread::sleep(Duration::from_millis(600));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
        });
        let client =
            ControlPlane::new(addr, Some("sekrit".into())).with_timeout(Duration::from_millis(100));
        let started = Instant::now();
        let err = client.sysstats().expect_err("slow response");
        let elapsed = started.elapsed();
        server.join().expect("mock server panicked");
        assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
        assert!(!err.to_string().contains("sekrit"));
        assert!(matches!(
            err,
            ControlPlaneError::Unreachable(e)
                if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
        ));
    }

    #[test]
    fn progressive_response_does_not_renew_read_budget() {
        let (addr, server) = serve_once(|mut stream| {
            stream
                .write_all(b"HTTP/1.1 200 OK\r\n\r\n")
                .expect("header");
            for _ in 0..30 {
                thread::sleep(Duration::from_millis(30));
                if stream.write_all(b"x").is_err() {
                    break;
                }
            }
        });
        let client = ControlPlane::new(addr, None).with_timeout(Duration::from_millis(200));
        let started = Instant::now();
        let readiness = client.ready();
        let elapsed = started.elapsed();
        server.join().expect("mock server panicked");
        assert_eq!(readiness, Readiness::Unreachable);
        assert!(elapsed < Duration::from_millis(700), "{elapsed:?}");
    }

    fn mock_once(response: &str) -> (String, thread::JoinHandle<()>) {
        let response = response.to_string();
        serve_once(move |mut stream| stream.write_all(response.as_bytes()).expect("write"))
    }

    fn serve_once(
        respond: impl FnOnce(TcpStream) + Send + 'static,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let reader = BufReader::new(stream.try_clone().expect("clone"));
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    break;
                }
            }
            respond(stream);
        });
        (addr, server)
    }
}
