//! One web request at a time, for online.rs and library.rs. Redirects are never followed, so a
//! server key cannot be passed on to another address.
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
        if host.is_empty() || port == 0 || !fine(host, ".-_[]:") || !fine(path, "/.-_~%") {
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
        let parts: Vec<u8> = h.split('.').filter_map(|p| p.parse().ok()).collect();
        let near = match parts[..] {
            // Home networks, this PC, and the range Tailscale uses (which encrypts by itself).
            [10 | 127, _, _, _] | [192, 168, _, _] => true,
            [172, b, _, _] => (16..32).contains(&b),
            [100, b, _, _] => (64..128).contains(&b),
            [_, _, _, _] => false,
            _ => !h.contains('.') || [".local", ".lan", ".home", ".internal", ".ts.net", ".home.arpa"].iter().any(|e| h.ends_with(e)),
        };
        !self.secure && !near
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

/// Returns the status number and what came back. `seconds` is how long the server may think.
pub fn send(method: PCWSTR, url: &Url, path: &str, headers: &str, body: Option<&str>, seconds: i32, limit: usize) -> Result<(u32, Vec<u8>)> {
    unsafe {
        let session = opened(WinHttpOpen(&HSTRING::from(concat!("Synorama/", env!("CARGO_PKG_VERSION"))), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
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
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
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
        for near in ["nas:7878", "192.168.0.2", "10.1.1.1:80", "172.20.0.3", "100.90.1.1", "nas.local", "box.tail1.ts.net", "https://tv.example.com"] {
            assert!(!e(near), "{near}");
        }
        for open in ["tv.example.com", "8.8.8.8:7878", "172.40.0.1"] {
            assert!(e(open), "{open}");
        }
    }
}
