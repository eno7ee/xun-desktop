use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const SOCKS5_VERSION: u8 = 5;
const CMD_CONNECT: u8 = 1;
const METHOD_NO_AUTH: u8 = 0;
const ATYP_IPV4: u8 = 1;

#[derive(Debug)]
pub enum Socks5ProbeOutcome {
    Connected { roundtrip: Duration },
    HandshakeOk { roundtrip: Duration },
    HandshakeOkConnectFailed { reply: u8, roundtrip: Duration },
    HandshakeRejected { method: u8 },
    BadResponse(&'static str),
    Io(std::io::Error),
}

impl fmt::Display for Socks5ProbeOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connected { roundtrip } => write!(f, "连通（{roundtrip:?}）"),
            Self::HandshakeOk { roundtrip } => write!(f, "入站握手通过（{roundtrip:?}）"),
            Self::HandshakeOkConnectFailed { reply, .. } => {
                write!(
                    f,
                    "握手成功但连接目标失败（{}）",
                    crate::connectivity::reply_detail(*reply)
                )
            }
            Self::HandshakeRejected { .. } => write!(f, "入站拒绝了无认证连接方式"),
            Self::BadResponse(why) => write!(f, "入站响应不是标准的 SOCKS5 格式：{why}"),
            Self::Io(e) => match e.kind() {
                std::io::ErrorKind::ConnectionRefused => write!(f, "连接被拒绝"),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                    write!(f, "连接超时")
                }
                _ => match e.raw_os_error() {
                    Some(code) => write!(f, "网络错误（系统错误码 {code}）"),
                    None => write!(f, "网络错误"),
                },
            },
        }
    }
}

impl Socks5ProbeOutcome {
    pub fn handshake_ok(&self) -> bool {
        matches!(
            self,
            Self::Connected { .. }
                | Self::HandshakeOk { .. }
                | Self::HandshakeOkConnectFailed { .. }
        )
    }
}

pub fn probe_socks5(
    proxy_addr: &str,
    connect_host: &str,
    connect_port: u16,
    timeout: Duration,
) -> Socks5ProbeOutcome {
    let started = Instant::now();
    let mut stream = match connect_negotiated(proxy_addr, timeout) {
        Ok(stream) => stream,
        Err(outcome) => return outcome,
    };

    let request = match build_connect_request(connect_host, connect_port) {
        Some(bytes) => bytes,
        None => return Socks5ProbeOutcome::BadResponse("目标主机无法编码为 IPv4 或域名"),
    };
    if let Err(e) = stream.write_all(&request) {
        return Socks5ProbeOutcome::Io(e);
    }

    let mut head = [0u8; 4];
    if let Err(e) = stream.read_exact(&mut head) {
        return Socks5ProbeOutcome::Io(e);
    }
    if head[0] != SOCKS5_VERSION {
        return Socks5ProbeOutcome::BadResponse("CONNECT 回复版本号非 5");
    }
    let reply = head[1];
    let rest_len = match head[3] {
        ATYP_IPV4 => 4 + 2,
        3 => {
            return consume_domain_reply(stream, reply, started);
        }
        4 => 16 + 2,
        _ => return Socks5ProbeOutcome::BadResponse("未知 ATYP"),
    };
    let mut rest = vec![0u8; rest_len];
    if let Err(e) = stream.read_exact(&mut rest) {
        return Socks5ProbeOutcome::Io(e);
    }
    classify_reply(reply, started)
}

pub fn probe_socks5_inbound(proxy_addr: &str, timeout: Duration) -> Socks5ProbeOutcome {
    let started = Instant::now();
    match connect_negotiated(proxy_addr, timeout) {
        Ok(_) => Socks5ProbeOutcome::HandshakeOk {
            roundtrip: started.elapsed(),
        },
        Err(outcome) => outcome,
    }
}

fn connect_negotiated(
    proxy_addr: &str,
    timeout: Duration,
) -> Result<TcpStream, Socks5ProbeOutcome> {
    let mut stream = TcpStream::connect(proxy_addr).map_err(Socks5ProbeOutcome::Io)?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|_| stream.set_write_timeout(Some(timeout)))
        .map_err(Socks5ProbeOutcome::Io)?;

    stream
        .write_all(&[SOCKS5_VERSION, 1, METHOD_NO_AUTH])
        .map_err(Socks5ProbeOutcome::Io)?;
    let mut method_reply = [0u8; 2];
    stream
        .read_exact(&mut method_reply)
        .map_err(Socks5ProbeOutcome::Io)?;
    if method_reply[0] != SOCKS5_VERSION {
        return Err(Socks5ProbeOutcome::BadResponse("方法协商版本号非 5"));
    }
    if method_reply[1] != METHOD_NO_AUTH {
        return Err(Socks5ProbeOutcome::HandshakeRejected {
            method: method_reply[1],
        });
    }
    Ok(stream)
}

fn consume_domain_reply(mut stream: TcpStream, reply: u8, started: Instant) -> Socks5ProbeOutcome {
    let mut len_buf = [0u8; 1];
    if stream.read_exact(&mut len_buf).is_err() {
        return Socks5ProbeOutcome::BadResponse("域名长度缺失");
    }
    let mut rest = vec![0u8; len_buf[0] as usize + 2];
    if stream.read_exact(&mut rest).is_err() {
        return Socks5ProbeOutcome::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "域名地址不完整",
        ));
    }
    classify_reply(reply, started)
}

fn classify_reply(reply: u8, started: Instant) -> Socks5ProbeOutcome {
    if reply == 0 {
        Socks5ProbeOutcome::Connected {
            roundtrip: started.elapsed(),
        }
    } else {
        Socks5ProbeOutcome::HandshakeOkConnectFailed {
            reply,
            roundtrip: started.elapsed(),
        }
    }
}

fn build_connect_request(host: &str, port: u16) -> Option<Vec<u8>> {
    let mut request = vec![SOCKS5_VERSION, CMD_CONNECT, 0];
    if let Ok(ipv4) = host.parse::<std::net::Ipv4Addr>() {
        request.push(ATYP_IPV4);
        request.extend_from_slice(&ipv4.octets());
    } else {
        let bytes = host.as_bytes();
        if bytes.is_empty() || bytes.len() > 255 {
            return None;
        }
        request.push(3);
        request.push(bytes.len() as u8);
        request.extend_from_slice(bytes);
    }
    request.extend_from_slice(&port.to_be_bytes());
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::net::TcpListener;
    use std::thread;

    const TIMEOUT: Duration = Duration::from_secs(2);

    fn mock_socks5(connect_reply: u8) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut greeting = [0u8; 3];
            reader.read_exact(&mut greeting).expect("greeting");
            let mut writer = stream;
            writer.write_all(&[5, 0]).expect("method reply");
            let mut head = [0u8; 4];
            reader.read_exact(&mut head).expect("connect head");
            let rest_len = match head[3] {
                1 => 6,
                3 => {
                    let mut len = [0u8; 1];
                    reader.read_exact(&mut len).expect("domain len");
                    len[0] as usize + 2
                }
                4 => 18,
                _ => panic!("mock 不支持的 ATYP"),
            };
            let mut rest = vec![0u8; rest_len];
            reader.read_exact(&mut rest).expect("connect rest");
            writer
                .write_all(&[5, connect_reply, 0, 1, 0, 0, 0, 0, 0, 0])
                .expect("connect reply");
        });
        (addr, server)
    }

    #[test]
    fn connected_when_reply_ok() {
        let (addr, server) = mock_socks5(0);
        let outcome = probe_socks5(&addr, "127.0.0.1", 443, TIMEOUT);
        assert!(
            matches!(outcome, Socks5ProbeOutcome::Connected { .. }),
            "实际 {outcome:?}"
        );
        assert!(outcome.handshake_ok());
        server.join().expect("mock panicked");
    }

    fn mock_socks5_domain_reply(connect_reply: u8) -> (String, thread::JoinHandle<()>) {
        const DOMAIN: &[u8] = b"gate.example.org";
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut greeting = [0u8; 3];
            reader.read_exact(&mut greeting).expect("greeting");
            let mut writer = stream;
            writer.write_all(&[5, 0]).expect("method reply");
            let mut head = [0u8; 4];
            reader.read_exact(&mut head).expect("connect head");
            assert_eq!(head[3], 3, "mock 场景按域名发起 CONNECT");
            let mut len = [0u8; 1];
            reader.read_exact(&mut len).expect("domain len");
            let mut rest = vec![0u8; len[0] as usize + 2];
            reader.read_exact(&mut rest).expect("connect rest");
            let mut reply = vec![5, connect_reply, 0, 3, DOMAIN.len() as u8];
            reply.extend_from_slice(DOMAIN);
            reply.extend_from_slice(&443_u16.to_be_bytes());
            writer.write_all(&reply).expect("connect reply");
        });
        (addr, server)
    }

    #[test]
    fn domain_form_reply_is_consumed_and_classified() {
        let (addr, server) = mock_socks5_domain_reply(0);
        let outcome = probe_socks5(&addr, "example.com", 443, TIMEOUT);
        assert!(
            matches!(outcome, Socks5ProbeOutcome::Connected { .. }),
            "域名形态回复应判成功，实际 {outcome:?}"
        );
        server.join().expect("mock panicked");
    }

    #[test]
    fn domain_form_reply_failure_is_classified() {
        let (addr, server) = mock_socks5_domain_reply(1);
        let outcome = probe_socks5(&addr, "example.com", 443, TIMEOUT);
        assert!(
            matches!(
                outcome,
                Socks5ProbeOutcome::HandshakeOkConnectFailed { reply: 1, .. }
            ),
            "域名形态失败回复应归类 connect 失败，实际 {outcome:?}"
        );
        server.join().expect("mock panicked");
    }

    fn mock_greeting_only() -> (String, thread::JoinHandle<bool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut greeting = [0u8; 3];
            reader.read_exact(&mut greeting).expect("greeting");
            let mut writer = stream;
            writer.write_all(&[5, 0]).expect("method reply");
            reader
                .get_ref()
                .set_read_timeout(Some(Duration::from_millis(300)))
                .expect("read timeout");
            let mut extra = [0u8; 1];
            !matches!(reader.read(&mut extra), Ok(read) if read > 0)
        });
        (addr, server)
    }

    #[test]
    fn inbound_probe_stops_after_the_greeting() {
        let (addr, server) = mock_greeting_only();
        let outcome = probe_socks5_inbound(&addr, TIMEOUT);
        assert!(
            matches!(outcome, Socks5ProbeOutcome::HandshakeOk { .. }),
            "实际 {outcome:?}"
        );
        assert!(outcome.handshake_ok());
        assert!(
            server.join().expect("mock panicked"),
            "入站探针不应发送 CONNECT"
        );
    }

    #[test]
    fn connect_failure_keeps_handshake_ok() {
        let (addr, server) = mock_socks5(5);
        let outcome = probe_socks5(&addr, "www.example.com", 443, TIMEOUT);
        assert!(
            matches!(
                outcome,
                Socks5ProbeOutcome::HandshakeOkConnectFailed { reply: 5, .. }
            ),
            "实际 {outcome:?}"
        );
        assert!(outcome.handshake_ok(), "REP=5 时握手仍应视为通过");
        server.join().expect("mock panicked");
    }

    #[test]
    fn unreachable_proxy_is_io_error() {
        let outcome = probe_socks5("127.0.0.1:1", "127.0.0.1", 443, TIMEOUT);
        assert!(
            matches!(outcome, Socks5ProbeOutcome::Io(_)),
            "实际 {outcome:?}"
        );
        assert!(!outcome.handshake_ok());
    }

    #[test]
    fn builds_ipv4_and_domain_frames() {
        let frame = build_connect_request("127.0.0.1", 443).expect("ipv4 frame");
        assert_eq!(frame, vec![5, 1, 0, 1, 127, 0, 0, 1, 0x01, 0xBB]);

        let frame = build_connect_request("www.example.com", 80).expect("domain frame");
        assert_eq!(frame[3], 3);
        assert_eq!(frame[4] as usize, "www.example.com".len());
        assert_eq!(&frame[5..5 + 15], b"www.example.com");
        assert_eq!(&frame[frame.len() - 2..], &[0x00, 0x50]);
    }

    #[test]
    fn rejects_invalid_hosts() {
        assert!(build_connect_request("", 1).is_none());
        let long = "a".repeat(256);
        assert!(build_connect_request(&long, 1).is_none());
    }
}
