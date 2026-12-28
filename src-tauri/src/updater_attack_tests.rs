//! Attacks on an update, against the updater the app ships and with the settings
//! it ships.
//!
//! Whoever controls what the app downloads as an update controls the computer, so
//! the signature is the one thing between a changed release file and everybody who
//! has the app. The updater here is the real plugin with the real
//! `tauri.conf.json`. Only its address is a server of this test, which plays the
//! attacker. [`tauri_plugin_updater::Update::download`] checks and returns the
//! file, so nothing is ever installed.
//!
//! `scripts/lib/attack/updates.mjs` is the other half: it stops a release whose
//! own files the built-in key does not accept.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use tauri_plugin_updater::{Error, UpdaterExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const UPDATE: &[u8] = b"the bytes of an update, as the release made them";

/// A signing key in the format of minisign, which is what the updater reads.
struct Signer {
    pair: Ed25519KeyPair,
    id: [u8; 8],
}

impl Signer {
    fn new(id: [u8; 8]) -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("a key");
        Self {
            pair: Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("a key"),
            id,
        }
    }

    fn public_key(&self) -> String {
        let key = [b"Ed", &self.id[..], self.pair.public_key().as_ref()].concat();
        STANDARD.encode(format!(
            "untrusted comment: test\n{}\n",
            STANDARD.encode(key)
        ))
    }

    fn sign(&self, data: &[u8], comment: &str) -> Vec<String> {
        let signature = self.pair.sign(data);
        let over_all = self
            .pair
            .sign(&[signature.as_ref(), comment.as_bytes()].concat());
        vec![
            "untrusted comment: test".into(),
            STANDARD.encode([b"Ed", &self.id[..], signature.as_ref()].concat()),
            format!("trusted comment: {comment}"),
            STANDARD.encode(over_all.as_ref()),
        ]
    }
}

fn encoded(lines: &[String]) -> String {
    STANDARD.encode(lines.join("\n") + "\n")
}

fn shipped_settings() -> serde_json::Value {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
    config["plugins"]["updater"].clone()
}

/// What the app gets when its update server offers `version` with `signature` and
/// then sends `file`. `None` is "no update". `key` replaces the built-in key.
async fn offered(
    version: &str,
    signature: String,
    file: Vec<u8>,
    key: Option<String>,
) -> Result<Option<Vec<u8>>, Error> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    let manifest = serde_json::json!({
        "version": version,
        "url": format!("{address}/file"),
        "signature": signature,
    })
    .to_string()
    .into_bytes();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                match stream.read_u8().await {
                    Ok(byte) => head.push(byte),
                    Err(_) => break,
                }
            }
            let body = if head.starts_with(b"GET /file") {
                &file
            } else {
                &manifest
            };
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
            let _ = stream.write_all(body).await;
        }
    });

    let app = crate::test_support::build_with(
        tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()),
        |context| {
            context.package_info_mut().version = "1.0.0".parse().expect("a version");
            context
                .config_mut()
                .plugins
                .0
                .insert("updater".into(), shipped_settings());
        },
    );
    let mut updater = app
        .handle()
        .updater_builder()
        .no_proxy()
        .endpoints(vec![address.parse().expect("an address")])?;
    if let Some(key) = key {
        updater = updater.pubkey(key);
    }
    let update = updater.build()?.check().await?;
    let got = match update {
        Some(update) => Some(update.download(|_, _| {}, || {}).await?),
        None => None,
    };
    server.abort();
    Ok(got)
}

/// The other tests only mean something because this one passes: a rightful update
/// arrives, over the same server and through the same calls.
#[tokio::test]
async fn an_update_with_the_right_signature_arrives() {
    let release = Signer::new(*b"release!");
    let signature = encoded(&release.sign(UPDATE, "file:app"));
    let got = offered(
        "2.0.0",
        signature,
        UPDATE.to_vec(),
        Some(release.public_key()),
    )
    .await
    .expect("a rightful update");
    assert_eq!(got.as_deref(), Some(UPDATE));
}

#[tokio::test]
async fn a_changed_update_is_refused() {
    let release = Signer::new(*b"release!");
    let rightful = release.sign(UPDATE, "file:app");

    let mut one_byte = UPDATE.to_vec();
    one_byte[7] ^= 1;
    let longer = [UPDATE, b"and more"].concat();
    let shorter = UPDATE[..UPDATE.len() - 1].to_vec();
    for (what, file) in [
        ("one changed byte", one_byte),
        ("more at the end", longer),
        ("less at the end", shorter),
        ("nothing", Vec::new()),
    ] {
        let got = offered(
            "2.0.0",
            encoded(&rightful),
            file,
            Some(release.public_key()),
        )
        .await;
        assert!(got.is_err(), "{what} was accepted");
    }
}

#[tokio::test]
async fn a_signature_that_is_not_for_this_file_from_this_key_is_refused() {
    let release = Signer::new(*b"release!");
    // Names itself like the release key, which is all that a key id proves.
    let stranger = Signer::new(*b"release!");
    let rightful = release.sign(UPDATE, "file:app");
    let mut renamed = rightful.clone();
    renamed[2] = "trusted comment: file:another-app".into();
    let mut half = rightful.clone();
    half.truncate(2);

    for (what, signature) in [
        (
            "a stranger's signature",
            encoded(&stranger.sign(UPDATE, "file:app")),
        ),
        (
            "the signature of another file",
            encoded(&release.sign(b"another", "file:app")),
        ),
        ("a signature with a changed comment", encoded(&renamed)),
        ("half a signature", encoded(&half)),
        ("an empty signature", String::new()),
    ] {
        let got = offered(
            "2.0.0",
            signature,
            UPDATE.to_vec(),
            Some(release.public_key()),
        )
        .await;
        assert!(got.is_err(), "{what} was accepted");
    }
}

/// The key the app is built with, not one from this test: a signature that is
/// right in every way, only from somebody else.
#[tokio::test]
async fn the_built_in_key_refuses_everybody_else() {
    let settings = shipped_settings();
    let pinned = settings["pubkey"].as_str().expect("a pinned key");
    let text = String::from_utf8(STANDARD.decode(pinned).expect("base64")).expect("text");
    let key = STANDARD
        .decode(text.lines().nth(1).expect("the key's line"))
        .expect("base64");
    let stranger = Signer::new(key[2..10].try_into().expect("a key id"));

    let signature = encoded(&stranger.sign(UPDATE, "file:app"));
    let got = offered("2.0.0", signature, UPDATE.to_vec(), None).await;
    assert!(matches!(got, Err(Error::Minisign(_))), "{got:?}");
}

/// An old release has a right signature and known holes. Offering it again would
/// be the way back into a computer that has the fix.
#[tokio::test]
async fn an_older_or_the_same_version_is_no_update() {
    let release = Signer::new(*b"release!");
    for version in ["0.9.9", "1.0.0", "1.0.0-beta.1"] {
        let signature = encoded(&release.sign(UPDATE, "file:app"));
        let got = offered(
            version,
            signature,
            UPDATE.to_vec(),
            Some(release.public_key()),
        )
        .await;
        assert!(matches!(got, Ok(None)), "{version}: {got:?}");
    }
    // The next one is, so the refusals above are about the version.
    let signature = encoded(&release.sign(UPDATE, "file:app"));
    let key = Some(release.public_key());
    let got = offered("1.0.1", signature, UPDATE.to_vec(), key).await;
    assert!(matches!(got, Ok(Some(_))), "{got:?}");
}

/// Each of these would let somebody on the way put in another answer.
#[test]
fn the_shipped_settings_leave_encryption_on() {
    let settings = shipped_settings();
    for (name, _) in settings.as_object().expect("an object") {
        assert!(
            !name.to_ascii_lowercase().starts_with("dangerous"),
            "{name} is set"
        );
    }
    let endpoints = settings["endpoints"].as_array().expect("endpoints");
    assert!(!endpoints.is_empty());
    for endpoint in endpoints {
        assert!(endpoint
            .as_str()
            .is_some_and(|url| url.starts_with("https://github.com/sarollahi/little-monkey/")));
    }
}
