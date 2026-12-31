//! TLS 1.3 pinned to the keys from pairing, and a frame channel over it.
//!
//! Both sides send a raw public key (RFC 7250) in place of a certificate and prove they hold
//! its private half in the handshake. The other Glint accepts only the host key it paired
//! with; the host accepts only the keys of the Glints paired with it. No certificate
//! authority, name or date is involved.

use std::io::{self, Read as _, Write as _};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{AlwaysResolvesClientRawPublicKeys, ClientConfig};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, ServerConfig};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};

use crate::keys::{Identity, PublicKey};
use crate::wire::{self, Decoder, Frame};

/// The provider every link uses: ring, which the tree builds already.
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn algorithms() -> WebPkiSupportedAlgorithms {
    rustls::crypto::ring::default_provider().signature_verification_algorithms
}

fn tls_error(error: rustls::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

/// The key a raw public key carries, when it is a key of ours.
fn key_of(cert: &CertificateDer<'_>) -> Result<PublicKey, rustls::Error> {
    PublicKey::from_spki(cert.as_ref()).ok_or(rustls::Error::InvalidCertificate(
        rustls::CertificateError::BadEncoding,
    ))
}

fn verify13(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature_with_raw_key(
        message,
        &SubjectPublicKeyInfoDer::from(cert.as_ref()),
        dss,
        &algorithms(),
    )
}

/// The other Glint's check of the host: its key is the one from pairing.
#[derive(Debug)]
struct PinnedHost(PublicKey);

impl ServerCertVerifier for PinnedHost {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if key_of(end_entity)? == self.0 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("a link speaks TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// Whether the host knows a key: one of the Glints paired with it.
pub(crate) type Known = Arc<dyn Fn(&PublicKey) -> bool + Send + Sync>;

/// The host's check of the other Glint: its key is one paired with this host.
struct PairedOnly(Known);

impl std::fmt::Debug for PairedOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PairedOnly")
    }
}

impl ClientCertVerifier for PairedOnly {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        if (self.0)(&key_of(end_entity)?) {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("a link speaks TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The other Glint's side of a connection to the host with key `host`.
pub(crate) fn client(me: &Identity, host: PublicKey) -> io::Result<rustls::ClientConnection> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_error)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedHost(host)))
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(
            me.certified().map_err(tls_error)?,
        )));
    // The name is not checked (the key is): any valid one does.
    let name = ServerName::try_from("glint.link").map_err(io::Error::other)?;
    rustls::ClientConnection::new(Arc::new(config), name).map_err(tls_error)
}

/// The host's side of a connection, taking the keys `known` knows.
pub(crate) fn server(me: &Identity, known: Known) -> io::Result<rustls::ServerConnection> {
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_error)?
        .with_client_cert_verifier(Arc::new(PairedOnly(known)))
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(
            me.certified().map_err(tls_error)?,
        )));
    rustls::ServerConnection::new(Arc::new(config)).map_err(tls_error)
}

/// What the other side sends, as it comes. A thread reads the socket all the time, whatever the
/// channel's own thread does: two sides that both write a lot would wait for each other for ever if
/// neither read, and a socket whose read timed out is not to be used again on Windows.
struct Incoming {
    pieces: Receiver<io::Result<Vec<u8>>>,
    /// The piece that is being given out.
    piece: io::Cursor<Vec<u8>>,
    /// How long a read waits for the next piece at most.
    wait: Duration,
}

impl Incoming {
    fn from(socket: &TcpStream) -> io::Result<Incoming> {
        let mut socket = socket.try_clone()?;
        socket.set_read_timeout(None)?;
        let (to, pieces) = mpsc::channel();
        std::thread::Builder::new()
            .name("glint-link socket".into())
            .spawn(move || {
                let mut buffer = [0u8; 16 * 1024];
                loop {
                    let piece = match socket.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(read) => Ok(buffer[..read].to_vec()),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(error) => Err(error),
                    };
                    let over = piece.is_err();
                    if to.send(piece).is_err() || over {
                        break;
                    }
                }
            })?;
        Ok(Incoming {
            pieces,
            piece: io::Cursor::default(),
            wait: Duration::ZERO,
        })
    }
}

impl io::Read for Incoming {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.piece.position() == self.piece.get_ref().len() as u64 {
            self.piece = match self.pieces.recv_timeout(self.wait) {
                Ok(piece) => io::Cursor::new(piece?),
                Err(RecvTimeoutError::Timeout) => return Err(io::ErrorKind::WouldBlock.into()),
                // The thread is done: the connection is over.
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
            };
        }
        self.piece.read(into)
    }
}

/// Frames over TLS over TCP, for one thread: [`Channel::recv`] waits at most as long as it is
/// told, so the same thread can send between reads.
pub(crate) struct Channel {
    tls: rustls::Connection,
    socket: TcpStream,
    incoming: Incoming,
    decoder: Decoder,
}

/// How long a handshake may take before the other side counts as away.
pub(crate) const HANDSHAKE: Duration = Duration::from_secs(10);

/// How long the host, when it ends a connection, waits for the other side to end it too.
const GOODBYE: Duration = Duration::from_secs(10);

impl Channel {
    /// Shakes hands over `socket`.
    pub(crate) fn new(
        tls: impl Into<rustls::Connection>,
        socket: TcpStream,
    ) -> io::Result<Channel> {
        let mut channel = Channel {
            tls: tls.into(),
            incoming: Incoming::from(&socket)?,
            socket,
            decoder: Decoder::default(),
        };
        match channel.shake_hands() {
            Ok(()) => Ok(channel),
            Err(error) => {
                // A key the host refused: the other side was told, and has to hear it.
                let host = matches!(channel.tls, rustls::Connection::Server(_));
                if host && error.kind() == io::ErrorKind::InvalidData {
                    channel.hang_up();
                }
                Err(error)
            }
        }
    }

    fn shake_hands(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + HANDSHAKE;
        while self.tls.is_handshaking() {
            self.flush()?;
            if !self.tls.is_handshaking() {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.read_some(left)? {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the handshake took too long",
                ));
            }
        }
        self.flush()
    }

    /// Gives up on the connection when the other side takes nothing for `wait`: a machine that fell
    /// asleep in the middle of a long message.
    pub(crate) fn give_up_after(&self, wait: Duration) -> io::Result<()> {
        self.socket.set_write_timeout(Some(wait))
    }

    /// The other side's key, as its handshake proved it.
    pub(crate) fn peer(&self) -> Option<PublicKey> {
        let certs = match &self.tls {
            rustls::Connection::Client(client) => client.peer_certificates(),
            rustls::Connection::Server(server) => server.peer_certificates(),
        }?;
        PublicKey::from_spki(certs.first()?.as_ref())
    }

    /// Sends what TLS has to send.
    fn flush(&mut self) -> io::Result<()> {
        while self.tls.wants_write() {
            self.tls.write_tls(&mut self.socket)?;
        }
        self.socket.flush()
    }

    /// Takes in what the other side sent, waiting for it at most `wait`: `false` when nothing came
    /// in that time.
    fn read_some(&mut self, wait: Duration) -> io::Result<bool> {
        self.incoming.wait = wait;
        match self.tls.read_tls(&mut self.incoming) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the other side closed the connection",
            )),
            Ok(_) => {
                let state = self.tls.process_new_packets();
                // An alert the other side must hear (a refused key) goes out before the error.
                self.flush().ok();
                state.map_err(tls_error)?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Sends one frame, a long one in parts: TLS holds 64 KB at most that did not go out yet.
    pub(crate) fn send(&mut self, frame: &Frame) -> io::Result<()> {
        let bytes = wire::encode(frame);
        let mut left = bytes.as_slice();
        while !left.is_empty() {
            let taken = self.tls.writer().write(left)?;
            left = &left[taken..];
            self.flush()?;
        }
        Ok(())
    }

    /// The next frame, waiting at most `wait` for it: `None` when none came in that time. What has
    /// come by now is seen with no wait at all too.
    pub(crate) fn recv(&mut self, wait: Duration) -> io::Result<Option<Frame>> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(frame) = self.decoder.next_frame()? {
                return Ok(Some(frame));
            }
            let mut plain = [0u8; 16 * 1024];
            match self.tls.reader().read(&mut plain) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the other side closed the connection",
                    ));
                }
                Ok(read) => {
                    self.decoder.push(&plain[..read]);
                    continue;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if !self.read_some(left)? && left.is_zero() {
                return Ok(None);
            }
        }
    }

    /// Ends the connection politely.
    pub(crate) fn close(&mut self) {
        self.tls.send_close_notify();
        self.flush().ok();
        self.socket.shutdown(Shutdown::Both).ok();
    }

    /// Ends the connection as the host does, whose word is the last: it takes what the other side
    /// still sends until that one ends the connection too. A socket closed with something unread,
    /// or sent something after that, resets the connection, and the reset can reach the other side
    /// before it has read the last it was sent: why it was refused, a program's exit code. Windows
    /// throws that away then.
    pub(crate) fn hang_up(&mut self) {
        self.tls.send_close_notify();
        self.flush().ok();
        self.socket.shutdown(Shutdown::Write).ok();
        let deadline = Instant::now() + GOODBYE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !matches!(self.incoming.pieces.recv_timeout(left), Ok(Ok(_))) {
                break;
            }
        }
        self.socket.shutdown(Shutdown::Both).ok();
    }
}

impl Drop for Channel {
    /// The thread that reads the socket has it too: letting go of it here would not end the
    /// connection.
    fn drop(&mut self) {
        self.socket.shutdown(Shutdown::Both).ok();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::{Ipv4Addr, SocketAddr, TcpListener};

    use super::*;
    use crate::wire::Msg;

    /// How long a test waits for what has to come.
    const WAIT: Duration = glint_platform::timing::HANG_GUARD;

    /// Not a hang guard: the time the end of a connection gets to reach the other side, since
    /// nothing tells of its arrival. In less, a test would pass without what it is about.
    const PASSES: Duration = Duration::from_millis(100);

    fn listen() -> (TcpListener, SocketAddr) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listens");
        let address = listener.local_addr().expect("a port");
        (listener, address)
    }

    /// The two ends of a link on this machine, their hands shaken.
    pub(crate) fn link() -> (Channel, Channel) {
        let me = Identity::generate().expect("a key");
        let host = Identity::generate().expect("a key");
        let (mine, its) = (me.public(), host.public());
        let (listener, address) = listen();
        let there = std::thread::spawn(move || {
            let (socket, _) = listener.accept().expect("a connection");
            let known: Known = Arc::new(move |key: &PublicKey| *key == mine);
            Channel::new(server(&host, known).expect("a host"), socket).expect("shakes hands")
        });
        let socket = TcpStream::connect(address).expect("connects");
        let here = Channel::new(client(&me, its).expect("a client"), socket).expect("shakes hands");
        (here, there.join().expect("the host's side"))
    }

    /// A refused side hears that it is refused, every time. It has sent its first request by then,
    /// which the host does not read.
    #[test]
    fn a_refusal_is_heard_every_time() {
        const TIMES: usize = 50;
        let host = Identity::generate().expect("a key");
        let its = host.public();
        let (listener, address) = listen();
        let there = std::thread::spawn(move || {
            for _ in 0..TIMES {
                let (socket, _) = listener.accept().expect("a connection");
                let tls = server(&host, Arc::new(|_: &PublicKey| false)).expect("a host");
                assert!(Channel::new(tls, socket).is_err(), "it knows nobody");
            }
        });
        let stranger = Identity::generate().expect("a key");
        for time in 0..TIMES {
            let socket = TcpStream::connect(address).expect("connects");
            let mut here = Channel::new(client(&stranger, its).expect("a client"), socket)
                .expect("its own half of the handshake");
            let hello = Frame::Control(Msg::Hello {
                version: "1.0.0".into(),
            });
            let end = here
                .send(&hello)
                .and_then(|()| here.recv(WAIT))
                .expect_err("refused");
            let alert = end
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>());
            assert!(
                matches!(alert, Some(rustls::Error::AlertReceived(_))),
                "time {time}: {end}"
            );
        }
        there.join().expect("the host's side");
    }

    /// A program that writes without a pause leaves the host no time to wait for the other side's
    /// word, which is seen all the same.
    #[test]
    fn a_look_without_a_wait_sees_what_came() {
        let (mut here, mut there) = link();
        assert_eq!(there.recv(Duration::ZERO).expect("the link is up"), None);
        let word = Frame::Control(Msg::Kill);
        here.send(&word).expect("sends");
        let deadline = Instant::now() + WAIT;
        let seen = loop {
            if let Some(frame) = there.recv(Duration::ZERO).expect("the link is up") {
                break frame;
            }
            assert!(Instant::now() < deadline, "nobody saw the word");
            std::thread::yield_now();
        };
        assert_eq!(seen, word);
    }

    /// A link gives the last words that came through it, and then its end.
    #[test]
    fn a_link_that_ends_gives_its_last_words_and_then_its_end() {
        let last = Frame::Control(Msg::Exited { code: Some(7) });
        let ends = |side: &mut Channel, how: &str| {
            let end = side.recv(WAIT).expect_err(how);
            assert_eq!(end.kind(), io::ErrorKind::UnexpectedEof, "{how}: {end}");
        };

        // The host hangs up when a program has ended, and the other side may only now say that
        // there is no more input.
        let (mut here, mut there) = link();
        there.send(&last).expect("sends");
        let ending = std::thread::spawn(move || there.hang_up());
        std::thread::sleep(PASSES);
        here.send(&Frame::Control(Msg::StdinClosed))
            .expect("a late word");
        std::thread::sleep(PASSES);
        let reset = here.socket.take_error().expect("the socket's state");
        assert!(reset.is_none(), "{reset:?}");
        assert_eq!(here.recv(WAIT).expect("hung up").as_ref(), Some(&last));
        ends(&mut here, "hung up");
        drop(here);
        ending.join().expect("the host's side");

        // The connection is over before this side reads: macOS sets no timeout on its socket then,
        // and a program's last lines were lost with "Invalid argument".
        let (mut here, mut there) = link();
        there.send(&last).expect("sends");
        here.socket.shutdown(Shutdown::Write).expect("closes");
        drop(there);
        std::thread::sleep(PASSES);
        assert_eq!(here.recv(WAIT).expect("over").as_ref(), Some(&last));
        ends(&mut here, "over");

        // The other side lets go of it without a goodbye.
        let (here, mut there) = link();
        drop(here);
        ends(&mut there, "let go of");
    }
}
