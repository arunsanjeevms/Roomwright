//! Talks to web servers through Windows' own HTTPS.
//!
//! Certificates are checked against what this PC trusts, and the proxy is the one that is
//! set in Windows. Redirections are never followed and no saved sign-in is ever offered,
//! so whatever is sent goes to exactly the address that was asked for.

use std::{ffi::c_void, io, ptr};

use url::{Host, Position, Url};
use windows::{
    Win32::{
        Foundation::WIN32_ERROR,
        Networking::WinHttp::{
            ERROR_WINHTTP_AUTODETECTION_FAILED, ERROR_WINHTTP_CANNOT_CONNECT,
            ERROR_WINHTTP_CLIENT_AUTH_CERT_NEEDED, ERROR_WINHTTP_CONNECTION_ERROR,
            ERROR_WINHTTP_INVALID_SERVER_RESPONSE, ERROR_WINHTTP_NAME_NOT_RESOLVED,
            ERROR_WINHTTP_SECURE_CHANNEL_ERROR, ERROR_WINHTTP_SECURE_FAILURE,
            ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_DISABLE_AUTHENTICATION,
            WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_ESCAPE_DISABLE,
            WINHTTP_FLAG_ESCAPE_DISABLE_QUERY, WINHTTP_FLAG_SECURE,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
            WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH, WINHTTP_OPEN_REQUEST_FLAGS,
            WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RAW_HEADERS_CRLF, WINHTTP_QUERY_STATUS_CODE,
            WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
            WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
            WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, WinHttpWriteData,
        },
    },
    core::PCWSTR,
};

use crate::{Doing, WinError, wide};

/// How much is sent or read at once.
const BLOCK: usize = 64 * 1024;
/// Longer answers than this are cut off. Nobody here asks for files.
const LONGEST_ANSWER: usize = 1 << 20;
/// In milliseconds: finding the server, reaching it, and each single step after that.
const PATIENCE: [i32; 4] = [15_000, 15_000, 30_000, 60_000];

#[derive(Debug, thiserror::Error)]
pub enum WebError {
    #[error("only addresses that begin with https:// are used, so that nobody can read along")]
    NotSecure,
    #[error("no server with that name was found")]
    NotFound,
    #[error("the server can't be reached")]
    Unreachable,
    #[error("the server took too long to answer")]
    TimedOut,
    #[error("this PC doesn't trust the server's certificate")]
    NotTrusted,
    #[error("the server asks for a certificate, which isn't possible here")]
    WantsCertificate,
    #[error("the connection broke off")]
    BrokeOff,
    #[error("the answer isn't one of a web server")]
    NotUnderstood,
    #[error("a header has characters in it that aren't allowed there")]
    BadHeader,
    #[error("it was stopped")]
    Stopped,
    #[error("the file can't be read: {0}")]
    File(io::Error),
    #[error(transparent)]
    Windows(WinError),
}

impl From<WinError> for WebError {
    fn from(error: WinError) -> Self {
        let is = |code: u32| error.source.code() == WIN32_ERROR(code).to_hresult();
        match () {
            () if is(ERROR_WINHTTP_NAME_NOT_RESOLVED) => Self::NotFound,
            () if is(ERROR_WINHTTP_CANNOT_CONNECT) || is(ERROR_WINHTTP_AUTODETECTION_FAILED) => {
                Self::Unreachable
            }
            () if is(ERROR_WINHTTP_TIMEOUT) => Self::TimedOut,
            () if is(ERROR_WINHTTP_SECURE_FAILURE) || is(ERROR_WINHTTP_SECURE_CHANNEL_ERROR) => {
                Self::NotTrusted
            }
            () if is(ERROR_WINHTTP_CLIENT_AUTH_CERT_NEEDED) => Self::WantsCertificate,
            () if is(ERROR_WINHTTP_CONNECTION_ERROR) => Self::BrokeOff,
            () if is(ERROR_WINHTTP_INVALID_SERVER_RESPONSE) => Self::NotUnderstood,
            () => Self::Windows(error),
        }
    }
}

/// Whether anything may be sent there. Without encryption, that's only this PC itself.
pub fn is_safe(address: &Url) -> bool {
    match address.scheme() {
        "https" => address.has_host(),
        "http" => is_this_pc(address),
        _ => false,
    }
}

fn is_this_pc(address: &Url) -> bool {
    match address.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

pub enum Body<'a> {
    Nothing,
    Bytes(&'a [u8]),
    /// Exactly this many bytes are read from it.
    From(&'a mut dyn io::Read, u64),
}

pub struct Request<'a, 'b> {
    pub method: &'a str,
    pub address: &'a Url,
    pub headers: &'a [(&'a str, String)],
    pub body: Body<'b>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn is_good(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(other, _)| other.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

struct Handle(*mut c_void);

// SAFETY: WinHTTP handles may be used from any thread. Only reading from one request on
// two threads at once would be wrong, and requests never leave the function that made them.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    fn new(handle: *mut c_void, doing: &'static str) -> Result<Self, WinError> {
        if handle.is_null() {
            return Err(WinError { doing, source: windows::core::Error::from_thread() });
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it was opened by WinHTTP and is closed only here.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Reuses connections, so it pays to keep it.
pub struct Web {
    by_proxy: Handle,
    direct: Handle,
}

impl Web {
    pub fn new() -> Result<Self, WebError> {
        let open = |access| -> Result<Handle, WebError> {
            // The name of the program and nothing about the school or this PC.
            let agent = wide("Roomwright");
            // SAFETY: the name ends with a zero and outlives the call.
            let session = unsafe {
                WinHttpOpen(PCWSTR(agent.as_ptr()), access, PCWSTR::null(), PCWSTR::null(), 0)
            };
            let session = Handle::new(session, "getting ready for the web")?;
            let [find, reach, send, receive] = PATIENCE;
            let versions =
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
            // SAFETY: the session is open.
            unsafe {
                WinHttpSetTimeouts(session.0, find, reach, send, receive)
                    .doing("setting time limits for the web")?;
            }
            set_option(&session, WINHTTP_OPTION_SECURE_PROTOCOLS, versions)?;
            Ok(session)
        };
        Ok(Self {
            by_proxy: open(WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY)?,
            direct: open(WINHTTP_ACCESS_TYPE_NO_PROXY)?,
        })
    }

    /// Sends a request and waits for the answer. `watch` hears how many bytes of the body
    /// are on their way, and stops everything by returning `false`.
    pub fn ask(
        &self,
        request: Request<'_, '_>,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<Answer, WebError> {
        let Request { method, address, headers, body } = request;
        if !is_safe(address) {
            return Err(WebError::NotSecure);
        }
        let host = wide(address.host_str().unwrap_or_default().trim_matches(['[', ']']));
        let port = address.port_or_known_default().unwrap_or(443);
        let session = if is_this_pc(address) { &self.direct } else { &self.by_proxy };
        // SAFETY: the session is open, and the name ends with a zero.
        let server = unsafe { WinHttpConnect(session.0, PCWSTR(host.as_ptr()), port, 0) };
        let server = Handle::new(server, "looking for a web server")?;

        // It is written the right way already, and a signature may cover it.
        let mut flags = WINHTTP_FLAG_ESCAPE_DISABLE.0 | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY.0;
        if address.scheme() == "https" {
            flags |= WINHTTP_FLAG_SECURE.0;
        }
        let (verb, path) =
            (wide(method), wide(&address[Position::BeforePath..Position::AfterQuery]));
        // SAFETY: all texts end with a zero and outlive the call.
        let request = unsafe {
            WinHttpOpenRequest(
                server.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_OPEN_REQUEST_FLAGS(flags),
            )
        };
        let request = Handle::new(request, "preparing a web request")?;
        let off =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        set_option(&request, WINHTTP_OPTION_DISABLE_FEATURE, off)?;
        for (name, value) in headers {
            add_header(&request, name, value)?;
        }
        if !watch(0) {
            return Err(WebError::Stopped);
        }
        send(&request, body, watch)?;
        read(&request)
    }
}

fn set_option(handle: &Handle, option: u32, value: u32) -> Result<(), WebError> {
    // SAFETY: the handle is open, and these options are 32-bit numbers.
    unsafe { WinHttpSetOption(Some(handle.0), option, Some(&value.to_ne_bytes())) }
        .doing("setting up the web")?;
    Ok(())
}

fn add_header(request: &Handle, name: &str, value: &str) -> Result<(), WebError> {
    // A line break would begin a header that nobody wanted.
    let is_plain = |text: &str| text.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    if name.is_empty() || name.contains(':') || !is_plain(name) || !is_plain(value) {
        return Err(WebError::BadHeader);
    }
    let line: Vec<u16> = format!("{name}: {value}").encode_utf16().collect();
    // SAFETY: the request is open.
    unsafe { WinHttpAddRequestHeaders(request.0, &line, WINHTTP_ADDREQ_FLAG_ADD) }
        .doing("writing a web request")?;
    Ok(())
}

fn send(
    request: &Handle,
    body: Body<'_>,
    watch: &mut dyn FnMut(u64) -> bool,
) -> Result<(), WebError> {
    let (from, length): (&mut dyn io::Read, u64) = match body {
        Body::Nothing => (&mut io::empty(), 0),
        Body::Bytes(bytes) => (&mut &*bytes, bytes.len() as u64),
        Body::From(from, length) => (from, length),
    };
    // Said in a header, because the number in the call ends at 4 GB.
    add_header(request, "Content-Length", &length.to_string())?;
    // SAFETY: the request is open, and nothing is handed over with it.
    unsafe {
        WinHttpSendRequest(request.0, None, None, 0, WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH, 0)
            .doing("sending a web request")?;
    }
    let (mut block, mut sent) = (vec![0; BLOCK], 0);
    while sent < length {
        let wanted = (length - sent).min(BLOCK as u64) as usize;
        from.read_exact(&mut block[..wanted]).map_err(WebError::File)?;
        let mut start = 0;
        while start < wanted {
            let part = &block[start..wanted];
            let mut taken = 0;
            // SAFETY: `part` is as long as we say, and is only read.
            let written = unsafe {
                let data = Some(part.as_ptr().cast());
                WinHttpWriteData(request.0, data, part.len() as u32, &mut taken)
            };
            if let Err(error) = written.doing("sending data to a web server") {
                // A server that doesn't want it may have said so and hung up.
                // SAFETY: the request is open.
                let has_answered = unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) };
                return if has_answered.is_ok() { Ok(()) } else { Err(error.into()) };
            }
            start += taken as usize;
        }
        sent += wanted as u64;
        if !watch(sent) {
            return Err(WebError::Stopped);
        }
    }
    // SAFETY: the request is open, and everything has been sent.
    unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) }
        .doing("waiting for a web server")?;
    Ok(())
}

fn read(request: &Handle) -> Result<Answer, WebError> {
    let mut status = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `status` has the size we say.
    unsafe {
        let wanted = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let to = Some(ptr::from_mut(&mut status).cast());
        WinHttpQueryHeaders(request.0, wanted, PCWSTR::null(), to, &mut size, ptr::null_mut())
            .doing("reading a web server's answer")?;
    }
    let mut body = Vec::new();
    let mut block = vec![0_u8; BLOCK];
    loop {
        let mut count = 0;
        // SAFETY: `block` has as much room as we say.
        unsafe {
            WinHttpReadData(request.0, block.as_mut_ptr().cast(), BLOCK as u32, &mut count)
                .doing("reading a web server's answer")?;
        }
        body.extend_from_slice(&block[..count as usize]);
        if count == 0 || body.len() >= LONGEST_ANSWER {
            break;
        }
    }
    Ok(Answer { status: status as u16, headers: read_headers(request), body })
}

fn read_headers(request: &Handle) -> Vec<(String, String)> {
    let mut size = 0;
    let what = WINHTTP_QUERY_RAW_HEADERS_CRLF;
    // SAFETY: without a buffer, only the size is told, in bytes.
    unsafe {
        let _ =
            WinHttpQueryHeaders(request.0, what, PCWSTR::null(), None, &mut size, ptr::null_mut());
    }
    let mut text = vec![0_u16; size as usize / 2 + 1];
    // SAFETY: `text` has at least the size that was asked for.
    let result = unsafe {
        let to = Some(text.as_mut_ptr().cast());
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), to, &mut size, ptr::null_mut())
    };
    if result.is_err() {
        return Vec::new();
    }
    let text = String::from_utf16_lossy(&text[..size as usize / 2]);
    let lines = text.lines().skip(1).filter_map(|line| line.split_once(':'));
    lines.map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned())).collect()
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        thread::{self, JoinHandle},
    };

    use super::*;

    /// Reads one request, with its body, and answers it.
    fn serve(stream: &mut TcpStream, answer: &str) -> (String, Vec<u8>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut head).unwrap() > 0, "it hung up after {head:?}");
        }
        let length = head.lines().find_map(|line| line.strip_prefix("Content-Length: "));
        let mut body = vec![0; length.map_or(0, |length| length.parse().unwrap())];
        reader.read_exact(&mut body).unwrap();
        stream.write_all(answer.as_bytes()).unwrap();
        (head, body)
    }

    /// A server on this PC that answers one request.
    fn server(answer: &'static str) -> (Url, JoinHandle<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let thread = thread::spawn(move || serve(&mut listener.accept().unwrap().0, answer));
        (Url::parse(&address).unwrap(), thread)
    }

    fn get(address: &Url) -> Request<'_, '_> {
        Request { method: "GET", address, headers: &[], body: Body::Nothing }
    }

    #[test]
    fn a_request_arrives_as_it_was_written() {
        let (address, server) =
            server("HTTP/1.1 201 Created\r\nETag: \"abc\"\r\nContent-Length: 5\r\n\r\nthere");
        let address = address.join("/day%201/L%C3%A9a%20+%20Tom.mp4?part=2&id=a%2Fb").unwrap();
        let body: Vec<u8> = (0..200_000_u32).map(|n| n as u8).collect();
        let mut steps = Vec::new();
        let request = Request {
            method: "PUT",
            address: &address,
            headers: &[("X-Kind", "film; new".into())],
            body: Body::From(&mut &*body, 200_000),
        };
        let answer = Web::new().unwrap().ask(request, &mut |sent| {
            steps.push(sent);
            true
        });
        let answer = answer.unwrap();
        assert_eq!((answer.status, answer.text().as_str()), (201, "there"));
        assert_eq!(answer.header("etag"), Some("\"abc\""));
        let (head, arrived) = server.join().unwrap();
        let first = "PUT /day%201/L%C3%A9a%20+%20Tom.mp4?part=2&id=a%2Fb HTTP/1.1\r\n";
        assert!(head.starts_with(first), "{head}");
        assert!(head.contains("\r\nX-Kind: film; new\r\n"), "{head}");
        assert!(arrived == body);
        assert_eq!(steps, [0, 65_536, 131_072, 196_608, 200_000]);
    }

    #[test]
    fn no_redirection_is_followed_and_no_sign_in_is_offered() {
        for answer in [
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n",
        ] {
            let (address, server) = server(answer);
            let answer = Web::new().unwrap().ask(get(&address), &mut |_| true).unwrap();
            assert!(matches!(answer.status, 302 | 401) && !answer.is_good());
            let (head, _) = server.join().unwrap();
            assert!(!head.contains("Authorization"), "{head}");
        }
    }

    #[test]
    fn an_early_refusal_is_heard() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut start = [0; 1000];
            stream.read_exact(&mut start).unwrap_or_default();
            let answer = "HTTP/1.1 413 Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(answer.as_bytes()).unwrap();
            // Reading on until the end keeps Windows from throwing the answer away.
            let _ = io::copy(&mut stream, &mut io::sink());
        });
        let body = vec![7; 3_000_000];
        let request = Request { body: Body::Bytes(&body), method: "PUT", ..get(&address) };
        let answer = Web::new().unwrap().ask(request, &mut |_| true).unwrap();
        assert_eq!(answer.status, 413);
        server.join().unwrap();
    }

    #[test]
    fn it_stops_when_it_should() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            io::copy(&mut listener.accept().unwrap().0, &mut io::sink()).unwrap_or(0)
        });
        let body = vec![7; 3_000_000];
        let request = Request { body: Body::Bytes(&body), method: "PUT", ..get(&address) };
        let result = Web::new().unwrap().ask(request, &mut |sent| sent < 200_000);
        assert!(matches!(result, Err(WebError::Stopped)), "{result:?}");
        assert!(server.join().unwrap() < 1_000_000);
    }

    #[test]
    fn only_encrypted_addresses_are_used() {
        let address = |text| Url::parse(text).unwrap();
        for text in ["https://school.example/x", "http://127.0.0.1:81/", "http://[::1]/"] {
            assert!(is_safe(&address(text)), "{text}");
        }
        for text in ["http://school.example/", "ftp://school.example/", "http://192.168.1.4/"] {
            let address = address(text);
            assert!(!is_safe(&address), "{text}");
            let result = Web::new().unwrap().ask(get(&address), &mut |_| true);
            assert!(matches!(result, Err(WebError::NotSecure)), "{result:?}");
        }
    }

    #[test]
    fn a_header_cannot_bring_another_one() {
        let address = Url::parse("http://127.0.0.1:9/").unwrap();
        for (name, value) in [("X-A", "b\r\nX-C: d"), ("X-A: b\r\nX-C", "d"), ("X-A", "é")] {
            let headers = [(name, value.to_owned())];
            let request = Request { headers: &headers, ..get(&address) };
            let result = Web::new().unwrap().ask(request, &mut |_| true);
            assert!(matches!(result, Err(WebError::BadHeader)), "{result:?}");
        }
    }

    #[test]
    fn nobody_there_is_told_as_such() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        drop(listener);
        let result = Web::new().unwrap().ask(get(&address), &mut |_| true);
        assert!(matches!(result, Err(WebError::Unreachable)), "{result:?}");
    }
    /// `ROOMWRIGHT_WEB=https://…` says which server, and the answer is printed.
    #[test]
    #[ignore = "talks to a real server"]
    fn what_a_server_says() {
        let Ok(address) = std::env::var("ROOMWRIGHT_WEB") else { return };
        let address = Url::parse(&address).unwrap();
        let answer = Web::new().unwrap().ask(get(&address), &mut |_| true);
        let answer = answer.map(|answer| (answer.status, answer.body.len()));
        println!("{}", answer.map_or_else(|error| error.to_string(), |it| format!("{it:?}")));
    }
}
