//! One web request at a time, for online.rs and library.rs. Redirects are never followed, so a
//! server key cannot be passed on to another address.
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinHttp::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// Without a slash at the end.
    pub path: String,
}

impl Url {
    /// Forgiving about what people type: "nas:7878" and "https://tv.example.com/sonarr/" both work.
    pub fn parse(text: &str) -> Option<Url> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        let (secure, rest) = if lower.starts_with("https://") {
            (true, &text[8..])
        } else if lower.starts_with("http://") {
            (false, &text[7..])
        } else if text.contains("://") {
            return None;
        } else {
            (false, text)
        };
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let (place, path) = rest.split_once('/').map_or((rest, ""), |(a, b)| (a, b));
        // An IPv6 address is written in brackets.
        let (host, port) = match place.rfind(':').filter(|at| !place[*at..].contains(']')) {
            Some(at) => (&place[..at], place[at + 1..].parse().ok()?),
            None => (place, if secure { 443 } else { 80 }),
        };
        let fine = |s: &str, extra: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
        let ipv6 = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')).and_then(|s| s.parse::<Ipv6Addr>().ok());
        if host.is_empty() || port == 0 || (ipv6.is_none() && !fine(host, ".-_")) || !fine(path, "/.-_~%") {
            return None;
        }
        let path = path.trim_matches('/');
        Some(Url { secure, host: host.to_string(), port, path: if path.is_empty() { String::new() } else { format!("/{path}") } })
    }

    pub fn text(&self) -> String {
        let (scheme, usual) = if self.secure { ("https", 443) } else { ("http", 80) };
        let port = if self.port == usual { String::new() } else { format!(":{}", self.port) };
        format!("{scheme}://{}{port}{}", self.host, self.path)
    }

    /// The key would cross the internet in the open.
    pub fn exposed(&self) -> bool {
        let h = self.host.to_ascii_lowercase();
        let local_v4 = |ip: Ipv4Addr| ip.is_private() || ip.is_loopback() || matches!(ip.octets(), [100, 64..=127, _, _]);
        let near = if let Ok(ip) = h.parse::<Ipv4Addr>() {
            local_v4(ip)
        } else if let Some(ip) = h.strip_prefix('[').and_then(|s| s.strip_suffix(']')).and_then(|s| s.parse::<Ipv6Addr>().ok()) {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.to_ipv4_mapped().is_some_and(local_v4)
        } else if !h.contains('.') {
            // Windows also accepts IPv4 as a single decimal, octal or hex number.
            !h.bytes().all(|b| b.is_ascii_digit()) && !h.starts_with("0x")
        } else {
            [".local", ".lan", ".home", ".internal", ".ts.net", ".home.arpa"].iter().any(|e| h.ends_with(e))
        };
        !self.secure && !near
    }

    fn proxy(&self) -> WINHTTP_ACCESS_TYPE {
        if self.secure { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY } else { WINHTTP_ACCESS_TYPE_NO_PROXY }
    }
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn opened(h: *mut core::ffi::c_void) -> Result<Handle> {
    if h.is_null() { Err(Error::from_win32()) } else { Ok(Handle(h)) }
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn remaining(deadline: Instant, now: Instant) -> Result<u32> {
    let ms = deadline.saturating_duration_since(now).as_millis();
    if ms == 0 { Err(HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT).into()) } else { Ok(ms.min(u32::MAX as u128) as u32) }
}

/// Keep the idle timeout, but also limit the whole download even if data keeps arriving.
pub fn send(method: PCWSTR, url: &Url, path: &str, headers: &str, body: Option<&str>, seconds: i32, limit: usize) -> Result<(u32, Vec<u8>)> {
    let deadline = Instant::now() + Duration::from_secs(2 * seconds as u64);
    unsafe {
        let session = opened(WinHttpOpen(&HSTRING::from(concat!("Synorama/", env!("CARGO_PKG_VERSION"))), url.proxy(), PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 6000, 6000, 8000, seconds * 1000)?;
        WinHttpSetOption(Some(session.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes()))?;
        let server = opened(WinHttpConnect(session.0, &HSTRING::from(&url.host), url.port, 0))?;
        let flags = if url.secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let whole = format!("{}{path}", url.path);
        let request = opened(WinHttpOpenRequest(server.0, method, &HSTRING::from(whole), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        let headers: Vec<u16> = headers.encode_utf16().collect();
        let body = body.unwrap_or("").as_bytes();
        let data = (!body.is_empty()).then_some(body.as_ptr().cast());
        WinHttpSendRequest(request.0, (!headers.is_empty()).then_some(&headers[..]), data, body.len() as u32, body.len() as u32, 0)?;
        let headers_left = remaining(deadline, Instant::now())?;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, Some(&headers_left.to_le_bytes()))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        let (mut all, mut part) = (Vec::new(), vec![0u8; 16384]);
        let mut timeout = seconds as u32 * 1000;
        loop {
            let left = remaining(deadline, Instant::now())?;
            if left < timeout {
                timeout = left;
                WinHttpSetOption(Some(request.0), WINHTTP_OPTION_RECEIVE_TIMEOUT, Some(&timeout.to_le_bytes()))?;
            }
            // A synchronous read may otherwise wait for a whole buffer while a
            // few more bytes keep arriving just inside the idle timeout.
            let mut available = 0;
            WinHttpQueryDataAvailable(request.0, &mut available)?;
            remaining(deadline, Instant::now())?;
            if available == 0 {
                break;
            }
            let mut n = 0;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), available.min(part.len() as u32), &mut n)?;
            if n == 0 {
                break;
            }
            all.extend_from_slice(&part[..n as usize]);
            if all.len() > limit {
                return Err(E_FAIL.into());
            }
        }
        Ok((status, all))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn addresses_are_read_as_typed() {
        let t = |s: &str| Url::parse(s).map(|u| u.text());
        assert_eq!(t(" 192.168.1.5:7878 ").unwrap(), "http://192.168.1.5:7878");
        assert_eq!(t("HTTPS://tv.example.com/sonarr/").unwrap(), "https://tv.example.com/sonarr");
        assert_eq!(t("http://[fd00::5]:8989").unwrap(), "http://[fd00::5]:8989");
        assert_eq!(t("nas").unwrap(), "http://nas");
        for bad in ["", "ftp://nas", "nas:port", "nas:0", "http://", "user@nas", "na s", "nas/a b", "nas\r\nX: y"] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_open_internet_addresses_are_flagged() {
        let e = |s: &str| Url::parse(s).unwrap().exposed();
        for near in ["nas:7878", "192.168.0.2", "10.1.1.1:80", "172.20.0.3", "100.90.1.1", "nas.local", "box.tail1.ts.net", "https://tv.example.com", "[::1]", "[fe80::2]", "[fd00::5]", "[::ffff:192.168.0.2]"] {
            assert!(!e(near), "{near}");
        }
        for open in ["tv.example.com", "8.8.8.8:7878", "172.40.0.1", "[2001:db8::1]", "[::ffff:8.8.8.8]", "134744072", "0x08080808", "10.1.2.3.example.com", "010.1.2.3"] {
            assert!(e(open), "{open}");
        }
    }

    #[test]
    fn only_https_uses_windows_proxies() {
        assert_eq!(Url::parse("http://box.tail.ts.net").unwrap().proxy(), WINHTTP_ACCESS_TYPE_NO_PROXY);
        assert_eq!(Url::parse("https://example.com").unwrap().proxy(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY);
    }

    fn local_reply(size: usize, write: impl FnOnce(TcpStream) + Send + 'static) -> (Url, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&listener.local_addr().unwrap().to_string()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            for line in BufReader::new(&client).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(client, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n").unwrap();
            write(client);
        });
        (url, server)
    }

    #[test]
    fn a_local_download_reads_the_whole_reply() {
        let (url, server) = local_reply(40_000, |mut client| client.write_all(&[b'x'; 40_000]).unwrap());
        let (status, body) = send(w!("GET"), &url, "/", "", None, 5, 40_000).unwrap();
        assert_eq!(status, 200);
        assert!(body == [b'x'; 40_000]);
        server.join().unwrap();
    }

    #[test]
    fn a_slow_local_download_times_out() {
        let (stop, done) = std::sync::mpsc::channel::<()>();
        let (url, server) = local_reply(30, move |mut client| {
            for _ in 0..30 {
                if client.write_all(b"x").is_err() || done.recv_timeout(Duration::from_millis(200)).is_ok() {
                    break;
                }
            }
        });
        let start = Instant::now();
        let result = send(w!("GET"), &url, "/", "", None, 1, 100);
        let _ = stop.send(());
        assert_eq!(result.unwrap_err().code(), HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT));
        assert!(start.elapsed() < Duration::from_secs(4));
        server.join().unwrap();
    }

    #[test]
    fn progress_does_not_extend_the_deadline() {
        let now = Instant::now();
        let end = now + Duration::from_secs(50);
        for second in [0, 20, 40, 49] {
            assert_eq!(remaining(end, now + Duration::from_secs(second)).unwrap(), (50 - second) as u32 * 1000);
        }
        assert_eq!(remaining(end, end).unwrap_err().code(), HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT));
    }
}
