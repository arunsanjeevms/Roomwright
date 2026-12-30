//! An encrypted connection to a server that isn't a web server, with Windows' own TLS.
//!
//! Only TLS 1.2 and 1.3 are spoken. A server's certificate has to be one that this PC
//! trusts, or one that somebody has confirmed: a school often makes its own, and nobody
//! else knows it.

use std::{
    ffi::c_void,
    fmt,
    io::{self, Read, Write},
    ptr,
};

use windows::{
    Win32::{
        Foundation::{
            CERT_E_CN_NO_MATCH, CERT_E_EXPIRED, CERT_E_REVOKED, CERT_E_UNTRUSTEDCA,
            CERT_E_UNTRUSTEDROOT, CERT_E_WRONG_USAGE, SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK,
            SEC_I_CONTEXT_EXPIRED, SEC_I_CONTINUE_NEEDED, SEC_I_RENEGOTIATE,
        },
        Security::{
            Authentication::Identity::{
                AcquireCredentialsHandleW, DecryptMessage, DeleteSecurityContext, EncryptMessage,
                FreeContextBuffer, FreeCredentialsHandle, ISC_REQ_ALLOCATE_MEMORY,
                ISC_REQ_CONFIDENTIALITY, ISC_REQ_EXTENDED_ERROR, ISC_REQ_REPLAY_DETECT,
                ISC_REQ_SEQUENCE_DETECT, ISC_REQ_STREAM, ISC_REQ_USE_SUPPLIED_CREDS,
                InitializeSecurityContextW, QueryContextAttributesW,
                SCH_CRED_MANUAL_CRED_VALIDATION, SCH_CRED_NO_DEFAULT_CREDS, SCH_CREDENTIALS,
                SCH_CREDENTIALS_VERSION, SCH_USE_STRONG_CRYPTO, SECBUFFER_ALERT, SECBUFFER_DATA,
                SECBUFFER_EMPTY, SECBUFFER_EXTRA, SECBUFFER_STREAM_HEADER,
                SECBUFFER_STREAM_TRAILER, SECBUFFER_TOKEN, SECBUFFER_VERSION,
                SECPKG_ATTR_REMOTE_CERT_CONTEXT, SECPKG_ATTR_STREAM_SIZES, SECPKG_CRED_OUTBOUND,
                SP_PROT_TLS1_2_CLIENT, SP_PROT_TLS1_3_CLIENT, SecBuffer, SecBufferDesc,
                SecPkgContext_StreamSizes, TLS_PARAMETERS, UNISP_NAME_W,
            },
            Credentials::SecHandle,
            Cryptography::{
                AUTHTYPE_SERVER, CERT_CHAIN_CONTEXT, CERT_CHAIN_PARA, CERT_CHAIN_POLICY_PARA,
                CERT_CHAIN_POLICY_SSL, CERT_CHAIN_POLICY_STATUS, CERT_CONTEXT, CERT_USAGE_MATCH,
                CTL_USAGE, CertFreeCertificateChain, CertFreeCertificateContext,
                CertGetCertificateChain, CertVerifyCertificateChainPolicy, HTTPSPolicyCallbackData,
                HTTPSPolicyCallbackData_0, USAGE_MATCH_TYPE_OR, szOID_PKIX_KP_SERVER_AUTH,
            },
        },
    },
    core::{HRESULT, PCWSTR, PSTR, PWSTR},
};

use crate::{Doing, WinError, wide};

/// How much is read from the network at once. One packet of TLS fits in.
const BLOCK: usize = 17 * 1024;
/// More than this never comes in one packet, so it isn't TLS.
const MOST_WAITING: usize = 256 * 1024;

/// Why a certificate isn't trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distrust {
    UnknownIssuer,
    OtherName,
    OutOfDate,
    Revoked,
    OtherPurpose,
    /// What Windows calls it.
    Other(i32),
}

impl Distrust {
    fn of(code: HRESULT) -> Self {
        match code {
            CERT_E_UNTRUSTEDROOT | CERT_E_UNTRUSTEDCA => Self::UnknownIssuer,
            CERT_E_CN_NO_MATCH => Self::OtherName,
            CERT_E_EXPIRED => Self::OutOfDate,
            CERT_E_REVOKED => Self::Revoked,
            CERT_E_WRONG_USAGE => Self::OtherPurpose,
            HRESULT(code) => Self::Other(code),
        }
    }
}

impl fmt::Display for Distrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownIssuer => "this PC doesn't know who made the server's certificate",
            Self::OtherName => "the server's certificate is for another name",
            Self::OutOfDate => "the server's certificate is out of date",
            Self::Revoked => "the server's certificate has been withdrawn",
            Self::OtherPurpose => "the server's certificate isn't made for servers",
            Self::Other(code) => {
                return write!(f, "this PC doesn't trust the server's certificate ({code:#010x})");
            }
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error(transparent)]
    Connection(io::Error),
    #[error("{reason}")]
    NotTrusted {
        /// The certificate itself, so that somebody can confirm it.
        certificate: Vec<u8>,
        reason: Distrust,
    },
    #[error("the server and this PC can't agree on an encryption ({:#010x})", .0.source.code().0)]
    NoAgreement(WinError),
    #[error(transparent)]
    Windows(WinError),
}

struct Credentials(SecHandle);

impl Credentials {
    fn new() -> Result<Self, WinError> {
        let mut parameters = TLS_PARAMETERS {
            grbitDisabledProtocols: !(SP_PROT_TLS1_2_CLIENT | SP_PROT_TLS1_3_CLIENT),
            ..Default::default()
        };
        // The certificate is checked here, and nothing of this user's is ever offered.
        let flags =
            SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS | SCH_USE_STRONG_CRYPTO;
        let wishes = SCH_CREDENTIALS {
            dwVersion: SCH_CREDENTIALS_VERSION,
            dwFlags: flags.0,
            cTlsParameters: 1,
            pTlsParameters: &raw mut parameters,
            ..Default::default()
        };
        let mut handle = SecHandle::default();
        // SAFETY: everything that is pointed to lives until the call returns.
        unsafe {
            AcquireCredentialsHandleW(
                PCWSTR::null(),
                UNISP_NAME_W,
                SECPKG_CRED_OUTBOUND,
                None,
                Some((&raw const wishes).cast()),
                None,
                None,
                &raw mut handle,
                None,
            )
        }
        .doing("getting ready to encrypt")?;
        Ok(Self(handle))
    }
}

impl Drop for Credentials {
    fn drop(&mut self) {
        // SAFETY: the handle is ours, and nothing uses it any more.
        let _ = unsafe { FreeCredentialsHandle(&raw const self.0) };
    }
}

struct Context(SecHandle);

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { DeleteSecurityContext(&raw const self.0) };
    }
}

fn buffer(kind: u32, bytes: &mut [u8]) -> SecBuffer {
    SecBuffer {
        cbBuffer: bytes.len() as u32,
        BufferType: kind,
        pvBuffer: bytes.as_mut_ptr().cast(),
    }
}

const EMPTY: SecBuffer =
    SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() };

fn described(buffers: &mut [SecBuffer]) -> SecBufferDesc {
    SecBufferDesc {
        ulVersion: SECBUFFER_VERSION,
        cBuffers: buffers.len() as u32,
        pBuffers: buffers.as_mut_ptr(),
    }
}

/// How many bytes at the end weren't used yet.
fn unused(buffers: &[SecBuffer]) -> usize {
    let extra = buffers.iter().find(|buffer| buffer.BufferType == SECBUFFER_EXTRA);
    extra.map_or(0, |extra| extra.cbBuffer as usize)
}

/// Drops everything but the last few bytes.
fn keep_last(bytes: &mut Vec<u8>, count: usize) {
    let used = bytes.len().saturating_sub(count);
    bytes.drain(..used);
}

/// How far the two sides are after a step.
enum Step {
    Agreed,
    /// It's the server's turn.
    TheirTurn,
    /// Only a part of what the server says has come.
    Incomplete,
}

pub struct Tls<S> {
    stream: S,
    // The connection goes before what it was made with.
    context: Context,
    credentials: Credentials,
    host: Vec<u16>,
    sizes: SecPkgContext_StreamSizes,
    /// What has come from the network and isn't understood yet.
    received: Vec<u8>,
    /// What was understood and nobody has read yet.
    plain: Vec<u8>,
    taken: usize,
    is_over: bool,
}

impl<S: Read + Write> Tls<S> {
    /// Encrypts a connection that is already there. If this PC doesn't trust the server's
    /// certificate for that name, `is_confirmed` is asked about it.
    pub fn start(
        stream: S,
        host: &str,
        is_confirmed: impl FnOnce(&[u8]) -> bool,
    ) -> Result<Self, TlsError> {
        let credentials = Credentials::new().map_err(TlsError::Windows)?;
        let host = wide(host);
        let (context, first) = begin(&credentials, &host)?;
        let mut tls = Self {
            stream,
            context,
            credentials,
            host,
            sizes: SecPkgContext_StreamSizes::default(),
            received: Vec::new(),
            plain: Vec::new(),
            taken: 0,
            is_over: false,
        };
        tls.stream.write_all(&first).map_err(TlsError::Connection)?;
        tls.agree()?;
        tls.check(is_confirmed)?;
        // SAFETY: Windows writes this kind of structure for this question.
        unsafe {
            QueryContextAttributesW(
                &raw const tls.context.0,
                SECPKG_ATTR_STREAM_SIZES,
                (&raw mut tls.sizes).cast(),
            )
        }
        .doing("asking how to encrypt")
        .map_err(TlsError::Windows)?;
        Ok(tls)
    }

    /// What everything goes through, such as for its settings.
    pub fn stream(&self) -> &S {
        &self.stream
    }

    /// Reads whatever has come. The end of the connection is an error, because a server
    /// says so before it goes.
    fn fill(&mut self) -> io::Result<()> {
        if self.received.len() > MOST_WAITING {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "this isn't TLS"));
        }
        let before = self.received.len();
        self.received.resize(before + BLOCK, 0);
        let count = self.stream.read(&mut self.received[before..]);
        self.received.truncate(before + count.as_ref().map_or(0, |count| *count));
        match count? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            _ => Ok(()),
        }
    }

    /// Goes back and forth until both sides know how to encrypt.
    fn agree(&mut self) -> Result<(), TlsError> {
        let mut needs_more = self.received.is_empty();
        loop {
            if needs_more {
                self.fill().map_err(TlsError::Connection)?;
            }
            let (result, answer) =
                step(&self.credentials, &self.context, &self.host, &mut self.received);
            if !answer.is_empty() {
                // If it went wrong, this tells the server why. It needn't arrive then.
                let sent = self.stream.write_all(&answer).and_then(|()| self.stream.flush());
                if result.is_ok() {
                    sent.map_err(TlsError::Connection)?;
                }
            }
            match result.map_err(TlsError::NoAgreement)? {
                Step::Agreed => return Ok(()),
                Step::TheirTurn => needs_more = self.received.is_empty(),
                Step::Incomplete => needs_more = true,
            }
        }
    }

    fn check(&self, is_confirmed: impl FnOnce(&[u8]) -> bool) -> Result<(), TlsError> {
        let mut context: *mut CERT_CONTEXT = ptr::null_mut();
        // SAFETY: Windows writes a pointer to a certificate for this question.
        unsafe {
            QueryContextAttributesW(
                &raw const self.context.0,
                SECPKG_ATTR_REMOTE_CERT_CONTEXT,
                (&raw mut context).cast(),
            )
        }
        .doing("reading the server's certificate")
        .map_err(TlsError::Windows)?;
        let certificate = Certificate(context);
        match certificate.distrust(&self.host).map_err(TlsError::Windows)? {
            None => Ok(()),
            Some(_) if is_confirmed(certificate.bytes()) => Ok(()),
            Some(reason) => {
                Err(TlsError::NotTrusted { certificate: certificate.bytes().to_vec(), reason })
            }
        }
    }

    /// Understands one more packet, if a whole one is there.
    fn decrypt(&mut self) -> io::Result<()> {
        if self.received.is_empty() {
            return self.fill();
        }
        let mut buffers = [buffer(SECBUFFER_DATA, &mut self.received), EMPTY, EMPTY, EMPTY];
        let description = described(&mut buffers);
        // SAFETY: the buffers point into `received`, which nobody else touches meanwhile.
        let code =
            unsafe { DecryptMessage(&raw const self.context.0, &raw const description, 0, None) };
        if code == SEC_E_INCOMPLETE_MESSAGE {
            return self.fill();
        }
        let rest = unused(&buffers);
        if code == SEC_E_OK {
            for buffer in buffers.iter().filter(|it| it.BufferType == SECBUFFER_DATA) {
                let start = buffer.pvBuffer as usize - self.received.as_ptr() as usize;
                let end = start + buffer.cbBuffer as usize;
                self.plain.extend_from_slice(&self.received[start..end]);
            }
        }
        keep_last(&mut self.received, rest);
        match code {
            SEC_E_OK => Ok(()),
            SEC_I_CONTEXT_EXPIRED => {
                self.is_over = true;
                Ok(())
            }
            // The server has something to say about the encryption, such as a new key.
            SEC_I_RENEGOTIATE => self.agree().map_err(|error| match error {
                TlsError::Connection(error) => error,
                error => io::Error::other(error),
            }),
            code => Err(io::Error::other(windows::core::Error::from(code))),
        }
    }

    fn encrypt(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        let (header, trailer) = (self.sizes.cbHeader as usize, self.sizes.cbTrailer as usize);
        let mut packet = vec![0; header + data.len() + trailer];
        packet[header..header + data.len()].copy_from_slice(data);
        let (first, rest) = packet.split_at_mut(header);
        let (middle, last) = rest.split_at_mut(data.len());
        let mut buffers = [
            buffer(SECBUFFER_STREAM_HEADER, first),
            buffer(SECBUFFER_DATA, middle),
            buffer(SECBUFFER_STREAM_TRAILER, last),
            EMPTY,
        ];
        let description = described(&mut buffers);
        // SAFETY: the buffers point into `packet`, which nobody else touches meanwhile.
        unsafe { EncryptMessage(&raw const self.context.0, 0, &raw const description, 0) }
            .ok()
            .map_err(io::Error::other)?;
        let length: usize = buffers[..3].iter().map(|buffer| buffer.cbBuffer as usize).sum();
        packet.truncate(length);
        Ok(packet)
    }
}

/// The first thing that this side says.
fn begin(credentials: &Credentials, host: &[u16]) -> Result<(Context, Vec<u8>), TlsError> {
    let mut context = SecHandle::default();
    let mut buffers = [SecBuffer { BufferType: SECBUFFER_TOKEN, ..EMPTY }];
    let mut description = described(&mut buffers);
    let mut attributes = 0;
    // SAFETY: everything that is pointed to lives until the call returns, and the name
    // ends with a zero.
    let code = unsafe {
        InitializeSecurityContextW(
            Some(&raw const credentials.0),
            None,
            Some(host.as_ptr()),
            WISHES,
            0,
            0,
            None,
            0,
            Some(&raw mut context),
            Some(&raw mut description),
            &raw mut attributes,
            None,
        )
    };
    let first = take(&buffers);
    if code == SEC_I_CONTINUE_NEEDED {
        return Ok((Context(context), first));
    }
    let error = WinError { doing: "beginning to encrypt", source: code.into() };
    Err(TlsError::Windows(error))
}

const WISHES: windows::Win32::Security::Authentication::Identity::ISC_REQ_FLAGS =
    windows::Win32::Security::Authentication::Identity::ISC_REQ_FLAGS(
        ISC_REQ_SEQUENCE_DETECT.0
            | ISC_REQ_REPLAY_DETECT.0
            | ISC_REQ_CONFIDENTIALITY.0
            | ISC_REQ_ALLOCATE_MEMORY.0
            | ISC_REQ_EXTENDED_ERROR.0
            | ISC_REQ_STREAM.0
            // If the server would like a certificate of ours, it hears that there is none.
            | ISC_REQ_USE_SUPPLIED_CREDS.0,
    );

/// Hands Windows what the server has said, and returns what this side has to answer.
fn step(
    credentials: &Credentials,
    context: &Context,
    host: &[u16],
    received: &mut Vec<u8>,
) -> (Result<Step, WinError>, Vec<u8>) {
    let mut input = [buffer(SECBUFFER_TOKEN, received), EMPTY];
    let input_description = described(&mut input);
    let mut output = [
        SecBuffer { BufferType: SECBUFFER_TOKEN, ..EMPTY },
        SecBuffer { BufferType: SECBUFFER_ALERT, ..EMPTY },
    ];
    let mut output_description = described(&mut output);
    let mut attributes = 0;
    // SAFETY: as above. The input points into `received`, which nobody else touches.
    let code = unsafe {
        InitializeSecurityContextW(
            Some(&raw const credentials.0),
            Some(&raw const context.0),
            Some(host.as_ptr()),
            WISHES,
            0,
            0,
            Some(&raw const input_description),
            0,
            None,
            Some(&raw mut output_description),
            &raw mut attributes,
            None,
        )
    };
    let answer = take(&output);
    let result = match code {
        SEC_E_OK => Ok(Step::Agreed),
        SEC_I_CONTINUE_NEEDED => Ok(Step::TheirTurn),
        SEC_E_INCOMPLETE_MESSAGE => return (Ok(Step::Incomplete), answer),
        code => Err(WinError { doing: "agreeing on an encryption", source: code.into() }),
    };
    let rest = unused(&input);
    keep_last(received, rest);
    (result, answer)
}

/// Copies what Windows has written and gives its memory back.
fn take(buffers: &[SecBuffer]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for buffer in buffers.iter().filter(|buffer| !buffer.pvBuffer.is_null()) {
        let length = buffer.cbBuffer as usize;
        // SAFETY: Windows has allocated so many bytes there, and they are ours to free.
        unsafe {
            bytes.extend_from_slice(std::slice::from_raw_parts(buffer.pvBuffer.cast(), length));
            let _ = FreeContextBuffer(buffer.pvBuffer);
        }
    }
    bytes
}

struct Certificate(*mut CERT_CONTEXT);

impl Certificate {
    fn bytes(&self) -> &[u8] {
        // SAFETY: the certificate is ours until it is dropped, and never changes.
        unsafe {
            let context = &*self.0;
            std::slice::from_raw_parts(context.pbCertEncoded, context.cbCertEncoded as usize)
        }
    }

    /// Why this PC doesn't trust it to be the server of that name, or `None` if it does.
    fn distrust(&self, host: &[u16]) -> Result<Option<Distrust>, WinError> {
        let mut usage = [PSTR(szOID_PKIX_KP_SERVER_AUTH.0.cast_mut())];
        let wishes = CERT_CHAIN_PARA {
            cbSize: size_of::<CERT_CHAIN_PARA>() as u32,
            RequestedUsage: CERT_USAGE_MATCH {
                dwType: USAGE_MATCH_TYPE_OR,
                Usage: CTL_USAGE { cUsageIdentifier: 1, rgpszUsageIdentifier: usage.as_mut_ptr() },
            },
            ..Default::default()
        };
        let mut chain: *mut CERT_CHAIN_CONTEXT = ptr::null_mut();
        // SAFETY: everything that is pointed to lives until the call returns. The store
        // holds what else the server has sent.
        unsafe {
            CertGetCertificateChain(
                None,
                self.0,
                None,
                Some((*self.0).hCertStore),
                &raw const wishes,
                0,
                None,
                &raw mut chain,
            )
        }
        .doing("following the server's certificate")?;
        let chain = Chain(chain);

        let mut name = host.to_vec();
        let mut server = HTTPSPolicyCallbackData {
            Anonymous: HTTPSPolicyCallbackData_0 {
                cbStruct: size_of::<HTTPSPolicyCallbackData>() as u32,
            },
            dwAuthType: AUTHTYPE_SERVER,
            fdwChecks: 0,
            pwszServerName: PWSTR(name.as_mut_ptr()),
        };
        let wishes = CERT_CHAIN_POLICY_PARA {
            cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
            pvExtraPolicyPara: (&raw mut server).cast::<c_void>(),
            ..Default::default()
        };
        let mut status = CERT_CHAIN_POLICY_STATUS {
            cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
            ..Default::default()
        };
        // SAFETY: as above.
        let checked = unsafe {
            CertVerifyCertificateChainPolicy(
                CERT_CHAIN_POLICY_SSL,
                chain.0,
                &raw const wishes,
                &raw mut status,
            )
        };
        checked.ok().doing("checking the server's certificate")?;
        let code = HRESULT(status.dwError as i32);
        Ok(code.is_err().then(|| Distrust::of(code)))
    }
}

impl Drop for Certificate {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nothing uses it any more.
        let _ = unsafe { CertFreeCertificateContext(Some(self.0)) };
    }
}

struct Chain(*mut CERT_CHAIN_CONTEXT);

impl Drop for Chain {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { CertFreeCertificateChain(self.0) };
    }
}

impl<S: Read + Write> Read for Tls<S> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.taken == self.plain.len() {
            if self.is_over || into.is_empty() {
                return Ok(0);
            }
            self.plain.clear();
            self.taken = 0;
            self.decrypt()?;
        }
        let count = into.len().min(self.plain.len() - self.taken);
        into[..count].copy_from_slice(&self.plain[self.taken..self.taken + count]);
        self.taken += count;
        Ok(count)
    }
}

impl<S: Read + Write> Write for Tls<S> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let most = (self.sizes.cbMaximumMessage as usize).max(1);
        let part = &data[..data.len().min(most)];
        if part.is_empty() {
            return Ok(0);
        }
        let packet = self.encrypt(part)?;
        self.stream.write_all(&packet)?;
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::{TcpListener, TcpStream},
        thread,
        time::Duration,
    };

    use super::*;

    /// Lets a made-up server do this with the first connection.
    fn against(
        server: impl FnOnce(TcpStream) + Send + 'static,
    ) -> Result<Tls<TcpStream>, TlsError> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || server(listener.accept().unwrap().0));
        let stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let result = Tls::start(stream, "db.school.example", |_| panic!("no certificate came"));
        server.join().unwrap();
        result
    }

    #[test]
    fn only_new_versions_are_offered_and_the_name_is_told() {
        let (tell, hear) = std::sync::mpsc::channel();
        let result = against(move |mut stream| {
            let mut head = [0; 5];
            stream.read_exact(&mut head).unwrap();
            let mut hello = vec![0; usize::from(u16::from_be_bytes([head[3], head[4]]))];
            stream.read_exact(&mut hello).unwrap();
            tell.send((head[0], hello)).unwrap();
        });
        assert!(matches!(result, Err(TlsError::Connection(_))));
        let (kind, hello) = hear.recv().unwrap();
        assert_eq!((kind, hello[0]), (22, 1), "a handshake that begins with a greeting");
        let has = |part: &[u8]| hello.windows(part.len()).any(|it| it == part);
        assert!(has(b"db.school.example"));
        // The list of versions: its number, its length, and then what is in it.
        assert!(has(&[0, 43, 0, 5, 4, 3, 4, 3, 3]), "TLS 1.3 and 1.2, nothing else");
    }

    #[test]
    fn what_isnt_tls_is_refused() {
        let result = against(|mut stream| {
            stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
            let _ = io::copy(&mut stream, &mut io::sink());
        });
        assert!(matches!(result, Err(TlsError::NoAgreement(_))), "{:?}", result.err());
    }

    #[test]
    fn reasons_are_put_into_words() {
        assert_eq!(Distrust::of(CERT_E_CN_NO_MATCH), Distrust::OtherName);
        let other = Distrust::of(HRESULT(0x800B_010A_u32 as i32));
        assert!(other.to_string().ends_with("(0x800b010a)"), "{other}");
    }

    /// `ROOMWRIGHT_TLS=port` says where a server on this PC sends back what it gets.
    #[test]
    #[ignore = "needs a server that somebody has started"]
    fn a_server_sends_everything_back() {
        let Ok(port) = std::env::var("ROOMWRIGHT_TLS") else { return };
        let start = |is_confirmed: bool| {
            let stream = TcpStream::connect(("127.0.0.1", port.parse().unwrap())).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            Tls::start(stream, "localhost", |_| is_confirmed)
        };
        match start(false).err() {
            Some(TlsError::NotTrusted { certificate, reason }) => {
                println!("not confirmed: {reason}, {} bytes", certificate.len());
            }
            Some(error) => return println!("{error}"),
            None => println!("trusted"),
        }
        let mut tls = start(true).unwrap();
        for size in [1, 100, 16_384, 16_385, 2_000_000] {
            let data: Vec<u8> = (0..size).map(|index: u32| (index * 7 / 3) as u8).collect();
            tls.write_all(&(size as u32).to_be_bytes()).unwrap();
            tls.write_all(&data).unwrap();
            let mut back = vec![0; data.len()];
            tls.read_exact(&mut back).unwrap();
            assert!(back == data, "{size} bytes came back changed");
        }
        tls.write_all(&0_u32.to_be_bytes()).unwrap();
        println!("everything came back, and then {:?}", tls.read(&mut [0; 10]));
    }

    /// `ROOMWRIGHT_TLS_HOST=name` says which server on the internet has a certificate
    /// that this PC should trust. Nothing is sent to it.
    #[test]
    #[ignore = "talks to a real server"]
    fn a_trusted_server_is_trusted() {
        let Ok(host) = std::env::var("ROOMWRIGHT_TLS_HOST") else { return };
        for name in [host.as_str(), "other.example"] {
            let stream = TcpStream::connect((host.as_str(), 443)).unwrap();
            let result = Tls::start(stream, name, |_| false);
            println!("{name}: {}", result.err().map_or("trusted".into(), |it| it.to_string()));
        }
    }
}
