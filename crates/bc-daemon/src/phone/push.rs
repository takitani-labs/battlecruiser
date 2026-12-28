//! Encrypts notifications (RFC 8291 / RFC 8188) and posts them to a browser's push service with VAPID (RFC 8292).

use crate::core::Input;
use crate::core::push::Delivery;
use crate::hub::Sender;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bc_proto::{Address, Millis, ThreadId};
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use ring::rand::{SecureRandom as _, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _};
use ring::{aead, agreement, hkdf};
use rustls::RootCertStore;
use rustls_pki_types::ServerName;
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsConnector;

/// Fixed record plaintext length (JSON + 0x02 delimiter + zero padding), so wire length hides content length.
const PADDED: usize = 2560;
const RECORD_SIZE: u32 = 4096;
const CONNECT_WAIT: Duration = Duration::from_secs(5);
const TRY_WAIT: Duration = Duration::from_secs(30);
const RETRIES: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
];
const VAPID_EXP_SECS: u64 = 12 * 3600;
const VAPID_SUB: &str = "mailto:admin@example.com";

#[derive(Serialize)]
struct Payload<'a> {
    thread: Option<ThreadId>,
    title: &'a str,
    text: &'a str,
    at: Millis,
    quiet: bool,
}

struct KeyLen(usize);

impl hkdf::KeyType for KeyLen {
    fn len(&self) -> usize {
        self.0
    }
}

/// Pure RFC 8291 + RFC 8188 single-record `aes128gcm` encryption. `plaintext` is the final record payload, including
/// the trailing `0x02` delimiter and any zero padding after it.
pub(crate) fn encrypt_with(
    salt: [u8; 16],
    as_public: &[u8],
    ecdh_secret: &[u8],
    ua_public: &[u8],
    auth: &[u8],
    plaintext: &[u8],
) -> Option<Vec<u8>> {
    if as_public.len() != 65 || ua_public.len() != 65 || auth.len() != 16 {
        return None;
    }
    if plaintext.len() + 16 > RECORD_SIZE as usize {
        return None;
    }
    let prk_key = hkdf::Salt::new(hkdf::HKDF_SHA256, auth).extract(ecdh_secret);
    let mut ikm = [0u8; 32];
    prk_key
        .expand(&[b"WebPush: info\0", ua_public, as_public], KeyLen(32))
        .ok()?
        .fill(&mut ikm)
        .ok()?;
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &salt).extract(&ikm);
    let mut cek = [0u8; 16];
    prk.expand(&[b"Content-Encoding: aes128gcm\0"], KeyLen(16))
        .ok()?
        .fill(&mut cek)
        .ok()?;
    let mut nonce_bytes = [0u8; 12];
    prk.expand(&[b"Content-Encoding: nonce\0"], KeyLen(12))
        .ok()?
        .fill(&mut nonce_bytes)
        .ok()?;

    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).ok()?);
    let nonce = aead::Nonce::assume_unique_for_key(nonce_bytes);
    let mut body = Vec::with_capacity(16 + 4 + 1 + 65 + plaintext.len() + 16);
    body.extend_from_slice(&salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.len() as u8);
    body.extend_from_slice(as_public);
    let start = body.len();
    body.extend_from_slice(plaintext);
    let tag = key
        .seal_in_place_separate_tag(nonce, aead::Aad::empty(), &mut body[start..])
        .ok()?;
    body.extend_from_slice(tag.as_ref());
    Some(body)
}

fn encrypt(address: &Address, json: &[u8]) -> Option<Vec<u8>> {
    if json.len() + 1 > PADDED {
        return None;
    }
    let ua_public = URL_SAFE_NO_PAD.decode(&address.p256dh).ok()?;
    let auth = URL_SAFE_NO_PAD.decode(&address.auth).ok()?;
    let mut record = Vec::with_capacity(PADDED);
    record.extend_from_slice(json);
    record.push(2);
    record.resize(PADDED, 0);

    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).ok()?;
    let ephemeral = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?;
    let as_public = ephemeral.compute_public_key().ok()?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &ua_public);
    agreement::agree_ephemeral(ephemeral, &peer, |ecdh_secret| {
        encrypt_with(
            salt,
            as_public.as_ref(),
            ecdh_secret,
            &ua_public,
            &auth,
            &record,
        )
    })
    .ok()?
}

fn audience(uri: &Uri) -> Option<String> {
    let scheme = uri.scheme_str()?;
    let host = uri.host()?;
    Some(match uri.port_u16() {
        Some(port) if port != 443 => format!("{scheme}://{host}:{port}"),
        _ => format!("{scheme}://{host}"),
    })
}

fn host_header(uri: &Uri) -> Option<String> {
    let host = uri.host()?;
    Some(match uri.port_u16() {
        Some(port) if port != 443 => format!("{host}:{port}"),
        _ => host.to_owned(),
    })
}

fn vapid_authorization(pkcs8: &[u8], uri: &Uri, now_secs: u64) -> Option<String> {
    let aud = audience(uri)?;
    let rng = SystemRandom::new();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &rng).ok()?;
    let header = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({
        "aud": aud,
        "exp": now_secs.saturating_add(VAPID_EXP_SECS),
        "sub": VAPID_SUB,
    });
    let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).ok()?);
    let signing_input = format!("{header}.{claims}");
    let sig = pair.sign(&rng, signing_input.as_bytes()).ok()?;
    let jwt = format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()));
    let key = URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());
    Some(format!("vapid t={jwt}, k={key}"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct Prepared {
    uri: Uri,
    host_header: String,
    authorization: String,
    topic: Option<String>,
    urgency: &'static str,
    body: Vec<u8>,
}

fn prepare(delivery: &Delivery, now_secs: u64) -> Option<Prepared> {
    let uri: Uri = delivery.address.endpoint.parse().ok()?;
    let host_header = host_header(&uri)?;
    let payload = Payload {
        thread: delivery.thread,
        title: &delivery.title,
        text: &delivery.text,
        at: delivery.at,
        quiet: delivery.quiet,
    };
    let json = serde_json::to_vec(&payload).ok()?;
    let body = encrypt(&delivery.address, &json)?;
    let authorization = vapid_authorization(&delivery.key, &uri, now_secs)?;
    let topic = delivery.thread.map(|id| format!("{:016x}", id.0 as u64));
    let urgency = if delivery.quiet { "normal" } else { "high" };
    Some(Prepared {
        uri,
        host_header,
        authorization,
        topic,
        urgency,
        body,
    })
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn attempt(prepared: &Prepared) -> Option<StatusCode> {
    timeout(TRY_WAIT, post(prepared)).await.ok()?
}

async fn post(prepared: &Prepared) -> Option<StatusCode> {
    let loaded = tokio::task::spawn_blocking(rustls_native_certs::load_native_certs)
        .await
        .ok()?;
    let mut roots = RootCertStore::empty();
    for cert in loaded.certs {
        let _ = roots.add(cert);
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];

    let raw_host = prepared.uri.host()?;
    let host = raw_host.trim_start_matches('[').trim_end_matches(']');
    let port = prepared.uri.port_u16().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host, port)).await.ok()?;
    let mut tcp = None;
    for addr in addrs {
        if let Ok(Ok(stream)) = timeout(CONNECT_WAIT, TcpStream::connect(addr)).await {
            tcp = Some(stream);
            break;
        }
    }
    let tcp = tcp?;
    let server = ServerName::try_from(host.to_owned()).ok()?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(server, tcp)
        .await
        .ok()?;

    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
        .await
        .ok()?;
    let _driver = AbortOnDrop(tokio::spawn(async move {
        let _ = conn.await;
    }));

    let path = prepared.uri.path_and_query().map_or("/", |pq| pq.as_str());
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("host", &prepared.host_header)
        .header("ttl", "86400")
        .header("urgency", prepared.urgency)
        .header("content-encoding", "aes128gcm")
        .header("content-type", "application/octet-stream")
        .header("content-length", prepared.body.len())
        .header("authorization", &prepared.authorization);
    if let Some(topic) = &prepared.topic {
        builder = builder.header("topic", topic);
    }
    let request = builder
        .body(Full::new(Bytes::from(prepared.body.clone())))
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    let status = response.status();
    drop(response);
    drop(sender);
    Some(status)
}

/// The daemon waits for a try that is under way when it ends, and for no other one.
pub async fn send(delivery: Delivery, hub: Sender, mut stop: watch::Receiver<bool>) {
    let Some(prepared) = prepare(&delivery, now_secs()) else {
        log!("Push failed: invalid delivery");
        return;
    };
    for i in 0..=RETRIES.len() {
        let status = attempt(&prepared).await;
        let again = match status {
            Some(status) if status.is_success() => return,
            None | Some(StatusCode::TOO_MANY_REQUESTS) => true,
            Some(status) => status.is_server_error(),
        };
        if again && let Some(&delay) = RETRIES.get(i) {
            tokio::select! {
                biased;
                _ = stop.wait_for(|stop| *stop) => {}
                () = sleep(delay) => continue,
            }
        }
        if let Some(StatusCode::NOT_FOUND | StatusCode::GONE) = status {
            let dead = Input::PushDead(delivery.phone, delivery.address);
            let _ = hub.send(dead.into()).await;
        }
        match status {
            Some(status) => log!("Push failed: {}", status.as_u16()),
            None => log!("Push failed: no response"),
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::PhoneId;
    use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

    #[test]
    fn rfc_8291_appendix_a_and_fixed_wire_length() {
        let decode = |s| URL_SAFE_NO_PAD.decode(s).unwrap();
        let as_public = decode(
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        );
        let ua_public = decode(
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        );
        let ecdh_secret = decode("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs");
        let salt: [u8; 16] = decode("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let auth = decode("BTBZMqHH6r4Tts7J_aSIgg");
        let mut plaintext = b"When I grow up, I want to be a watermelon".to_vec();
        plaintext.push(2);

        let body = encrypt_with(
            salt,
            &as_public,
            &ecdh_secret,
            &ua_public,
            &auth,
            &plaintext,
        )
        .unwrap();
        let expected = decode(
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
        );
        assert_eq!(body.len(), 144);
        assert_eq!(body, expected);

        let address = Address {
            endpoint: "https://push.example/send".into(),
            p256dh: URL_SAFE_NO_PAD.encode(&ua_public),
            auth: URL_SAFE_NO_PAD.encode(&auth),
        };
        let short = encrypt(&address, br#"{"title":"a","text":"b"}"#).unwrap();
        let long = encrypt(
            &address,
            format!(
                r#"{{"title":"{}","text":"{}"}}"#,
                "x".repeat(100),
                "y".repeat(300)
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(short.len(), long.len());
        assert_eq!(short.len(), 16 + 4 + 1 + 65 + PADDED + 16);
    }

    #[tokio::test]
    async fn a_daemon_that_ends_waits_for_no_second_try() {
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let theirs = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        // Nobody listens there any more.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("https://{}/one", closed.local_addr().unwrap());
        drop(closed);
        let delivery = Delivery {
            phone: PhoneId(1),
            address: Address {
                endpoint,
                p256dh: URL_SAFE_NO_PAD.encode(theirs.compute_public_key().unwrap()),
                auth: URL_SAFE_NO_PAD.encode([7u8; 16]),
            },
            key: key.as_ref().to_vec(),
            thread: None,
            title: "a".into(),
            text: "b".into(),
            at: 0,
            quiet: false,
        };
        let (hub, _heard) = tokio::sync::mpsc::channel(1);
        let (ends, stop) = watch::channel(false);
        let sending = send(delivery, hub, stop);
        tokio::pin!(sending);
        let soon = Duration::from_secs(1);
        assert!(timeout(soon, &mut sending).await.is_err(), "it tries again");
        ends.send_replace(true);
        // A try that has begun may still use its time. All of them would take minutes.
        assert!(timeout(TRY_WAIT * 2, sending).await.is_ok());
    }

    #[test]
    fn vapid_jwt_signature_claims_and_privacy() {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .unwrap()
            .as_ref()
            .to_vec();
        let ua_key = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let ua_pub = ua_key.compute_public_key().unwrap();
        let now = 1_700_000_000u64;

        for (endpoint, expected_aud, expected_host) in [
            (
                "https://fcm.googleapis.com/fcm/send/abc",
                "https://fcm.googleapis.com",
                "fcm.googleapis.com",
            ),
            (
                "https://fcm.googleapis.com:443/fcm/send/abc",
                "https://fcm.googleapis.com",
                "fcm.googleapis.com",
            ),
            (
                "https://push.example:8443/v1/abc",
                "https://push.example:8443",
                "push.example:8443",
            ),
        ] {
            let delivery = Delivery {
                phone: PhoneId(1),
                address: Address {
                    endpoint: endpoint.into(),
                    p256dh: URL_SAFE_NO_PAD.encode(ua_pub.as_ref()),
                    auth: URL_SAFE_NO_PAD.encode([7u8; 16]),
                },
                key: pkcs8.clone(),
                thread: Some(ThreadId(42)),
                title: "Secret Project Title".into(),
                text: "Secret Battlecruiser Notification Text".into(),
                at: 1234,
                quiet: false,
            };
            let prepared = prepare(&delivery, now).unwrap();
            assert_eq!(prepared.host_header, expected_host);
            assert_eq!(prepared.topic.as_deref(), Some("000000000000002a"));
            assert_eq!(prepared.urgency, "high");

            let rest = prepared.authorization.strip_prefix("vapid t=").unwrap();
            let (jwt, key_b64) = rest.split_once(", k=").unwrap();
            let parts: Vec<&str> = jwt.split('.').collect();
            assert_eq!(parts.len(), 3);

            let pub_bytes = URL_SAFE_NO_PAD.decode(key_b64).unwrap();
            assert_eq!(pub_bytes.len(), 65);
            let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_bytes)
                .verify(signing_input.as_bytes(), &sig_bytes)
                .unwrap();

            let header: serde_json::Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
            assert_eq!(header["typ"], "JWT");
            assert_eq!(header["alg"], "ES256");

            let claims: serde_json::Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
            assert_eq!(claims["aud"], expected_aud);
            assert_eq!(claims["exp"], now + 12 * 3600);
            assert_eq!(claims["sub"], "mailto:admin@example.com");

            let headers_text = format!(
                "{} {} {:?} {}",
                prepared.host_header, prepared.authorization, prepared.topic, prepared.urgency
            );
            for forbidden in [
                "Secret",
                "Project",
                "Title",
                "Notification",
                "Battlecruiser",
                "battlecruiser",
            ] {
                assert!(!headers_text.contains(forbidden), "{forbidden}");
                assert!(!claims.to_string().contains(forbidden), "{forbidden}");
            }
        }
    }
}
