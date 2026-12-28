//! Pairing with the short code over real TLS, the way the phone app does it.
//!
//! The code carries no certificate, only the SHA-256 of one. What has to hold is
//! therefore about the connection as much as about the store: the phone talks to
//! the certificate that the code names and to no other, and the node takes each
//! code once, unchanged and in time. The client below trusts nothing but the
//! digest, like the native part of the phone app; the listener, the certificate
//! handling and the store are the ones that ship.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::api::RemoteApi;
use super::protocol::{
    certificate_fingerprint, sha256_hex, DeviceCapability, PairAcceptResponse, PairingBootstrap,
    RemoteAction, RemoteHostConfig, RemoteScopes, REMOTE_PROTOCOL_VERSION,
};
use super::store::{RemoteSecretStore, RemoteStore};
use super::{now_ms, serve_listener_for_test};
use crate::daemon::store::DaemonPaths;

// An identity made for this test only; nothing else trusts or uses it.
const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----
MIIBkDCCATagAwIBAgIUF6uRO3gNJ0Jx78wQ4R9BbOfFMxMwCgYIKoZIzj0EAwIw
IjEgMB4GA1UEAwwXbGl0dGxlLW1vbmtleS10ZXN0LW5vZGUwIBcNMjAwMTAxMDAw
MDAwWhgPMjEyMDAxMDEwMDAwMDBaMCIxIDAeBgNVBAMMF2xpdHRsZS1tb25rZXkt
dGVzdC1ub2RlMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE5ybu13m0ATP9zica
101/1F1HfnxPyT8mdYGyS99V1VPFBGgma4y7a9sHLLzXD5NydUV5gx1+BiA30oiG
FnQSnKNIMEYwHQYDVR0OBBYEFDXqbJWYKQwKXzI+4rBsxQveKr7DMA8GA1UdEwEB
/wQFMAMBAf8wFAYDVR0RBA0wC4IJbm9kZS50ZXN0MAoGCCqGSM49BAMCA0gAMEUC
IQDcsejB4FjOh3b7ZX6GQmwnVVMmn0LSMzgknqINaXWg8wIgCUKQ8yNosNZGqvD0
J0ieUf/PpiGVrWqyaQ/rU/JrBgI=
-----END CERTIFICATE-----
";
const PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgZZx2bTGeY3unvUic
ZYVQvo31xEwEgjAZMRdq3cS9oSKhRANCAATnJu7XebQBM/3OJxrXTX/UXUd+fE/J
PyZ1gbJL31XVU8UEaCZrjLtr2wcsvNcPk3J1RXmDHX4GIDfSiIYWdBKc
-----END PRIVATE KEY-----
";

#[derive(Default)]
struct MemorySecrets(Mutex<HashMap<String, Vec<u8>>>);

impl RemoteSecretStore for MemorySecrets {
    fn get(&self, slot: &str) -> Result<Vec<u8>, String> {
        let secrets = self.0.lock().unwrap();
        secrets
            .get(slot)
            .cloned()
            .ok_or_else(|| "missing secret".to_string())
    }
    fn set(&self, slot: &str, secret: &[u8]) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .insert(slot.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, slot: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(slot);
        Ok(())
    }
}

struct Node {
    root: PathBuf,
    paths: DaemonPaths,
    host: RemoteHostConfig,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Node {
    async fn start() -> Self {
        let root =
            std::env::temp_dir().join(format!("little-monkey-pairing-{}", uuid::Uuid::new_v4()));
        let paths = DaemonPaths::under(&root);
        paths.ensure().unwrap();
        let (certificate_path, private_key_path) = (root.join("node.crt"), root.join("node.key"));
        std::fs::write(&certificate_path, CERTIFICATE).unwrap();
        std::fs::write(&private_key_path, PRIVATE_KEY).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let host = RemoteHostConfig {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            runner_id: "runner-one".into(),
            listen: address.to_string(),
            advertise_url: format!("https://{address}"),
            certificate_path: certificate_path.display().to_string(),
            private_key_path: private_key_path.display().to_string(),
            certificate_sha256: certificate_fingerprint(CERTIFICATE.as_bytes()).unwrap(),
            enabled: true,
        };
        let store = RemoteStore::open(&paths.root).unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let api = RemoteApi::injected(paths.clone(), host.clone(), store, secrets);
        let served = host.clone();
        tokio::spawn(async move { serve_listener_for_test(listener, &served, api).await });
        Self { root, paths, host }
    }

    /// The code for a new invitation, which ends so many seconds from now.
    fn code(&self, ends_in_seconds: i64) -> PairingBootstrap {
        let expires_at_ms = now_ms()
            .unwrap()
            .saturating_add_signed(ends_in_seconds * 1_000);
        let scopes = RemoteScopes {
            actions: BTreeSet::from([RemoteAction::ViewRuns]),
            run_ids: BTreeSet::new(),
            workspace_ids: BTreeSet::from(["home".to_string()]),
            max_artifact_bytes: 1_024,
        };
        let capabilities = BTreeSet::from([DeviceCapability::ViewRuns]);
        let invitation = RemoteStore::open(&self.paths.root)
            .unwrap()
            .create_invitation_with_capabilities(
                &scopes,
                &capabilities,
                expires_at_ms - 60_000,
                expires_at_ms,
            )
            .unwrap();
        PairingBootstrap {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            runner_id: self.host.runner_id.clone(),
            runner_url: self.host.advertise_url.clone(),
            pairing_id: invitation.pairing_id,
            pairing_token: invitation.token,
            certificate_sha256: self.host.certificate_sha256.clone(),
            expires_at_ms: invitation.expires_at_ms,
        }
    }
}

#[derive(Debug)]
struct OnlyThisDigest {
    sha256: String,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for OnlyThisDigest {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if sha256_hex(certificate) == self.sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the pinned certificate".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, certificate, signature, algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, certificate, signature, algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// What a phone does with a code that it scanned, except that it does not look
/// at the expiry first: the node has to refuse by itself.
async fn pair(code: &PairingBootstrap) -> Result<(u16, Value), String> {
    let code = PairingBootstrap::from_uri(&code.to_uri()?)?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = OnlyThisDigest {
        sha256: code.certificate_sha256.clone(),
        provider: provider.clone(),
    };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let address = code
        .runner_url
        .strip_prefix("https://")
        .ok_or("not HTTPS")?;
    let socket = TcpStream::connect(address)
        .await
        .map_err(|error| error.to_string())?;
    // Not the name in the certificate: the digest alone decides.
    let name = ServerName::try_from("phone.invalid").map_err(|error| error.to_string())?;
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, socket)
        .await
        .map_err(|error| error.to_string())?;
    let body = serde_json::json!({
        "protocol_version": REMOTE_PROTOCOL_VERSION,
        "pairing_id": code.pairing_id,
        "pairing_token": code.pairing_token,
        "device_name": "Phone",
    })
    .to_string();
    let request = format!(
        "POST /v1/remote/pairings/accept HTTP/1.1\r\nhost: {address}\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    tls.write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut answer = String::new();
    tls.read_to_string(&mut answer)
        .await
        .map_err(|error| error.to_string())?;
    let (head, body) = answer.split_once("\r\n\r\n").ok_or("no answer")?;
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or("no status")?;
    Ok((
        status,
        serde_json::from_str(body).map_err(|error| error.to_string())?,
    ))
}

async fn refusal(code: &PairingBootstrap) -> String {
    let (status, body) = pair(code).await.unwrap();
    assert_eq!(status, 403, "{body}");
    body.to_string()
}

#[tokio::test]
async fn a_scanned_code_pairs_with_the_pinned_node_and_only_once() {
    let node = Node::start().await;
    let code = node.code(60);
    code.validate(now_ms().unwrap()).unwrap();
    let (status, body) = pair(&code).await.unwrap();
    assert_eq!(status, 201, "{body}");
    let accepted: PairAcceptResponse = serde_json::from_value(body).unwrap();
    assert_eq!(accepted.runner_id, code.runner_id);
    // The code does not say what it grants, so the answer has to.
    assert_eq!(
        accepted.capabilities,
        BTreeSet::from([DeviceCapability::ViewRuns])
    );
    assert!(refusal(&code).await.contains("already consumed"));
}

#[tokio::test]
async fn an_expired_code_is_refused_by_the_phone_and_by_the_node() {
    let node = Node::start().await;
    let code = node.code(-1);
    assert!(code
        .validate(now_ms().unwrap())
        .unwrap_err()
        .contains("expired"));
    assert!(refusal(&code).await.contains("expired"));
}

#[tokio::test]
async fn an_altered_code_is_refused_and_leaves_the_real_one_usable() {
    let node = Node::start().await;
    let code = node.code(60);
    let other = node.code(60);
    let token = PairingBootstrap {
        pairing_token: other.pairing_token,
        ..code.clone()
    };
    assert!(refusal(&token).await.contains("token is invalid"));
    let handle = PairingBootstrap {
        pairing_id: "pair-unknown".into(),
        ..code.clone()
    };
    assert!(refusal(&handle)
        .await
        .contains("Unknown pairing invitation"));
    assert_eq!(pair(&code).await.unwrap().0, 201);
}

#[tokio::test]
async fn another_certificate_than_the_one_in_the_code_never_gets_the_token() {
    let node = Node::start().await;
    let code = node.code(60);
    let wrong = PairingBootstrap {
        certificate_sha256: "ab".repeat(32),
        ..code.clone()
    };
    assert!(pair(&wrong)
        .await
        .unwrap_err()
        .contains("not the pinned certificate"));
    // Had the token been sent, it would be used up now.
    assert_eq!(pair(&code).await.unwrap().0, 201);
}
