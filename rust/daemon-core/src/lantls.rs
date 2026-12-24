//! What protects a link between two members on one LAN, which others are on too: TLS 1.3 (rustls), each end proving the
//! key the mesh already knows it by. The key itself is what's shown (a raw public key, RFC 7250): there are no
//! certificates and no authority. A key is known here by a link made before, or by the word of a member that's linked
//! (Mesh::learn), as for a link over Tailscale; never by the word of the one that shows it.
//!
//! One that isn't a member learns this host's key, which TLS shows before it asks for theirs, and no more: not which
//! members it knows either, since a key's looked for among them only once the other end's proved it's theirs.

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme,
    client::{
        AlwaysResolvesClientRawPublicKeys,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, verify_tls13_signature_with_raw_key},
    pki_types::{
        CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime, alg_id,
    },
    server::{
        AlwaysResolvesServerRawPublicKeys,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::{CertifiedKey, public_key_to_spki},
};

/// This host's mesh key, as TLS shows and signs with it.
#[derive(Clone, Debug)]
pub(crate) struct Own(Arc<CertifiedKey>);

impl Own {
    pub(crate) fn new(seed: &[u8; 32]) -> Result<Self, Error> {
        // (RFC 8410's PKCS #8 form of an Ed25519 key: a fixed start, then the seed)
        const START: [u8; 16] = [0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20];
        let der = PrivatePkcs8KeyDer::from([START.as_slice(), seed].concat());
        let key = rustls::crypto::aws_lc_rs::sign::any_eddsa_type(&der)?;
        let shown = key.public_key().ok_or_else(|| Error::General("no public key".into()))?;
        let shown = CertificateDer::from(shown.as_ref().to_vec());
        Ok(Self(Arc::new(CertifiedKey::new(vec![shown], key))))
    }

    /// Links taken from the members with these keys (as the mesh keeps them), and no one else.
    pub(crate) fn listener(&self, members: &[String]) -> Result<Arc<ServerConfig>, Error> {
        let known = Known::new(members);
        let config = ServerConfig::builder_with_provider(known.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(Arc::new(known))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(self.0.clone())));
        Ok(Arc::new(config))
    }

    /// A link to the member with this key, and no one else.
    pub(crate) fn dialer(&self, member: &str) -> Result<Arc<ClientConfig>, Error> {
        let known = Known::new(&[member.to_owned()]);
        let mut config = ClientConfig::builder_with_provider(known.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous() // (rustls's word for any check but the web's: here the one key it may be)
            .with_custom_certificate_verifier(Arc::new(known))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(self.0.clone())));
        config.enable_sni = false;
        Ok(Arc::new(config))
    }
}

/// A member's key as TLS shows it (None: not a key).
fn shown(key: &str) -> Option<SubjectPublicKeyInfoDer<'static>> {
    let key = STANDARD.decode(key).ok().filter(|k| k.len() == 32)?;
    Some(public_key_to_spki(&alg_id::ED25519, key))
}

/// Is what an end showed (and proved) this member's key?
pub(crate) fn is(certificates: Option<&[CertificateDer<'_>]>, key: &str) -> bool {
    matches!((certificates, shown(key)), (Some([one]), Some(key)) if one.as_ref() == key.as_ref())
}

/// The only keys the other end may have.
#[derive(Debug)]
struct Known {
    keys: Vec<SubjectPublicKeyInfoDer<'static>>,
    provider: Arc<CryptoProvider>,
}

impl Known {
    fn new(members: &[String]) -> Self {
        Self {
            keys: members.iter().filter_map(|k| shown(k)).collect(),
            provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        }
    }

    /// Something shown as a key alone: whose, once it's proved (signed).
    fn a_key(end: &CertificateDer<'_>, more: &[CertificateDer<'_>]) -> Result<(), Error> {
        // (an Ed25519 key's: a fixed start, then 32 bytes)
        let start = public_key_to_spki(&alg_id::ED25519, [0; 32]);
        let one = more.is_empty() && end.len() == start.len() && end[..start.len() - 32] == start[..start.len() - 32];
        one.then_some(()).ok_or_else(turned_away)
    }

    fn signed(
        &self,
        message: &[u8],
        end: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let proved = verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(end.as_ref()),
            signature,
            &self.provider.signature_verification_algorithms,
        )
        .map_err(|_| turned_away())?;
        self.keys.iter().any(|k| k.as_ref() == end.as_ref()).then_some(proved).ok_or_else(turned_away)
    }
}

/// The one thing said of any key that won't do, so that nothing's learned of why.
fn turned_away() -> Error {
    Error::General("not a member of the mesh".into())
}

fn only_tls13() -> Result<HandshakeSignatureValid, Error> {
    Err(Error::General("only TLS 1.3".into()))
}

impl ClientCertVerifier for Known {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        Self::a_key(end, more).map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        only_tls13()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        end: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, end, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ServerCertVerifier for Known {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        more: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Self::a_key(end, more).map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        only_tls13()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        end: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, end, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn member(n: u8) -> (Own, String) {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[n; 32]).unwrap();
        (Own::new(&[n; 32]).unwrap(), STANDARD.encode(pair.public_key().as_ref()))
    }

    /// A dialer that looks for a member's key and a listener that takes some: does a word get across?
    async fn meets(dialer: &Own, wants: &str, listener: &Own, takes: &[String]) -> bool {
        let (near, far) = tokio::io::duplex(16 * 1024);
        let connector = tokio_rustls::TlsConnector::from(dialer.dialer(wants).unwrap());
        let acceptor = tokio_rustls::TlsAcceptor::from(listener.listener(takes).unwrap());
        let dial = async {
            let mut stream = connector.connect(ServerName::try_from("mesh").unwrap(), near).await.ok()?;
            stream.write_all(b"hello").await.ok()?;
            stream.flush().await.ok()?;
            let mut got = [0; 2];
            stream.read_exact(&mut got).await.ok()
        };
        let take = async {
            let mut stream = acceptor.accept(far).await.ok()?;
            let mut got = [0; 5];
            stream.read_exact(&mut got).await.ok()?;
            assert_eq!(&got, b"hello");
            stream.write_all(b"ok").await.ok()?;
            stream.flush().await.ok()
        };
        let (dialed, taken) = tokio::join!(dial, take);
        dialed.is_some() && taken.is_some()
    }

    #[tokio::test]
    async fn only_members_that_know_each_other_meet() {
        let ((a, a_key), (b, b_key), (_, c_key)) = (member(1), member(2), member(3));
        assert!(meets(&a, &b_key, &b, &[c_key.clone(), a_key.clone()]).await);
        assert!(!meets(&a, &b_key, &b, std::slice::from_ref(&c_key)).await, "a dialer the listener doesn't know");
        assert!(!meets(&a, &b_key, &b, &[]).await, "a listener that knows no one");
        assert!(!meets(&a, &c_key, &b, &[a_key]).await, "another member than the one dialed");
    }

    /// The listener's end of a meeting with config, and what the dialer heard of it.
    async fn turned_down(config: ClientConfig, listener: &Own, takes: &[String]) -> (String, String) {
        let (near, far) = tokio::io::duplex(16 * 1024);
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let acceptor = tokio_rustls::TlsAcceptor::from(listener.listener(takes).unwrap());
        let dial = async {
            let mut stream = match connector.connect(ServerName::try_from("mesh").unwrap(), near).await {
                Ok(stream) => stream,
                Err(e) => return e.to_string(),
            };
            stream.read_u8().await.unwrap_err().to_string()
        };
        let take = async { acceptor.accept(far).await.map(drop).unwrap_err().to_string() };
        let (heard, why) = tokio::join!(dial, take);
        (why, heard)
    }

    fn dialing(listener: &str, with: Arc<dyn rustls::client::ResolvesClientCert>) -> ClientConfig {
        let known = Known::new(&[listener.to_owned()]);
        ClientConfig::builder_with_provider(known.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(known))
            .with_client_cert_resolver(with)
    }

    /// One that could show a key, and shows none.
    #[derive(Debug)]
    struct Nothing;

    impl rustls::client::ResolvesClientCert for Nothing {
        fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
            None
        }

        fn only_raw_public_keys(&self) -> bool {
            true
        }

        fn has_certs(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn one_that_shows_no_key_is_turned_away() {
        let ((_, a_key), (b, b_key)) = (member(1), member(2));
        let (why, _) = turned_down(dialing(&b_key, Arc::new(Nothing)), &b, &[a_key]).await;
        assert!(why.contains("no certificates"), "{why}");
    }

    /// Showing a member's key without having it is met just as showing a stranger's is: who's known here isn't told.
    #[tokio::test]
    async fn who_the_members_are_isnt_told() {
        let ((a, a_key), (b, b_key), (c, _)) = (member(1), member(2), member(3));
        let with = |shown: &Own, signs: &Own| {
            let key = CertifiedKey::new(shown.0.cert.clone(), signs.0.key.clone());
            Arc::new(AlwaysResolvesClientRawPublicKeys::new(Arc::new(key)))
        };
        let takes = std::slice::from_ref(&a_key);
        let member_unproved = turned_down(dialing(&b_key, with(&a, &c)), &b, takes).await;
        let stranger_unproved = turned_down(dialing(&b_key, with(&b, &c)), &b, takes).await;
        let stranger = turned_down(dialing(&b_key, with(&c, &c)), &b, takes).await;
        assert_eq!(member_unproved, stranger_unproved);
        assert_eq!(member_unproved, stranger);
    }

    #[test]
    fn a_key_shown_is_told_from_another() {
        let ((a, a_key), (_, b_key)) = (member(1), member(2));
        assert!(is(Some(&a.0.cert), &a_key));
        assert!(!is(Some(&a.0.cert), &b_key) && !is(None, &a_key) && !is(Some(&[]), &a_key) && !is(Some(&a.0.cert), "x"));
    }
}
