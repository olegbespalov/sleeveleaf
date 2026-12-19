//! Desktop collection pairing. The scanner owns a separate listener and trust.
use crate::{
    collection_sync::{Message, PairRequest, Paired, PairingCode, Protocol, Source},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_server::{
    Handle,
    tls_rustls::{RustlsConfig, from_tcp_rustls},
};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;
use uuid::Uuid;

const PORT: u16 = 8766;
const PAIRING_LIFETIME: Duration = Duration::from_secs(120);
const TOKEN_LENGTH: usize = 64;
const PAIR_PATH: &str = "/collection/v1/pair";
const SOURCE_PATH: &str = "/collection/v1/source";

#[derive(Clone)]
pub struct Device {
    pub id: Uuid,
    pub name: String,
}

pub enum Status {
    Idle,
    Code,
    Approval(Device),
}

struct Attempt {
    expires: Instant,
    phase: Phase,
}

enum Phase {
    Code([u8; 32]),
    Approval {
        device: Device,
        reply: oneshot::Sender<Result<Paired, StatusCode>>,
    },
}

impl Attempt {
    fn active(&self) -> bool {
        Instant::now() < self.expires
            && match &self.phase {
                Phase::Code(_) => true,
                Phase::Approval { reply, .. } => !reply.is_closed(),
            }
    }
}

struct Shared {
    db: PathBuf,
    attempt: Mutex<Option<Attempt>>,
    pairing_lifetime: Duration,
    ip: Ipv4Addr,
}

impl Shared {
    fn attempt(&self) -> Result<MutexGuard<'_, Option<Attempt>>, StatusCode> {
        let mut attempt = self
            .attempt
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if attempt.as_ref().is_some_and(|attempt| !attempt.active()) {
            *attempt = None;
        }
        Ok(attempt)
    }
}

pub struct Server {
    pub id: Uuid,
    pub endpoint: String,
    public_key_sha256: String,
    shared: Arc<Shared>,
    handle: Handle,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.shutdown();
        self.cancel();
    }
}

impl Server {
    pub fn bind(ip: Ipv4Addr, db: PathBuf) -> Result<(Self, impl Future<Output = io::Result<()>>)> {
        ensure!(
            ip.is_private(),
            "collection sharing requires a private IPv4 address"
        );
        let socket = TcpListener::bind((ip, PORT)).or_else(|error| {
            if error.kind() == io::ErrorKind::AddrInUse {
                TcpListener::bind((ip, 0))
            } else {
                Err(error)
            }
        })?;
        let (server, run, _) = Self::from_listener(ip, db, socket, PAIRING_LIFETIME)?;
        Ok((server, run))
    }

    fn from_listener(
        ip: Ipv4Addr,
        db: PathBuf,
        socket: TcpListener,
        pairing_lifetime: Duration,
    ) -> Result<(Self, impl Future<Output = io::Result<()>> + use<>, Vec<u8>)> {
        socket.set_nonblocking(true)?;
        let endpoint = format!("https://{}", socket.local_addr()?);
        let key = load_or_create_key(&db.with_extension("sync-key"))?;
        let public_key_sha256 = format!("{:x}", Sha256::digest(key.public_key_der()));
        // The certificate matches the current address. Its key survives an address change.
        let cert = CertificateParams::new(vec![ip.to_string()])?.self_signed(&key)?;
        #[expect(deprecated, reason = "Use the same ring TLS provider as the scanner")]
        let provider = rustls::crypto::ring::default_provider();
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )?;
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let tls = RustlsConfig::from_config(Arc::new(tls));
        let shared = Arc::new(Shared {
            db,
            attempt: Mutex::new(None),
            pairing_lifetime,
            ip,
        });
        let app = Router::new()
            .route(PAIR_PATH, post(pair))
            .route(SOURCE_PATH, get(source))
            .layer(DefaultBodyLimit::max(4096))
            .layer(middleware::from_fn_with_state(
                shared.clone(),
                private_request,
            ))
            .with_state(shared.clone());
        let handle = Handle::new();
        let server = Self {
            id: Uuid::new_v4(),
            endpoint,
            public_key_sha256,
            shared,
            handle: handle.clone(),
        };
        let run = async move {
            from_tcp_rustls(socket, tls)
                .handle(handle)
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await
        };
        Ok((server, run, cert.der().to_vec()))
    }

    pub fn new_code(&self) -> Result<Message<PairingCode>> {
        let mut attempt = self
            .shared
            .attempt()
            .map_err(|status| anyhow::anyhow!(status))?;
        ensure!(attempt.is_none(), "pairing already in progress");
        let secret = token();
        *attempt = Some(Attempt {
            expires: Instant::now() + self.shared.pairing_lifetime,
            phase: Phase::Code(digest(&secret)),
        });
        Ok(Message::new(PairingCode {
            endpoint: self.endpoint.clone(),
            public_key_sha256: self.public_key_sha256.clone(),
            secret,
        }))
    }

    pub fn status(&self) -> Status {
        let Ok(attempt) = self.shared.attempt() else {
            return Status::Idle;
        };
        match attempt.as_ref().map(|attempt| &attempt.phase) {
            None => Status::Idle,
            Some(Phase::Code(_)) => Status::Code,
            Some(Phase::Approval { device, .. }) => Status::Approval(device.clone()),
        }
    }

    pub fn cancel(&self) {
        if let Ok(mut attempt) = self.shared.attempt() {
            *attempt = None;
        }
    }

    pub fn decide(&self, id: Uuid, approve: bool) -> Result<bool> {
        let mut slot = self
            .shared
            .attempt()
            .map_err(|status| anyhow::anyhow!(status))?;
        let matches = slot.as_ref().is_some_and(
            |attempt| matches!(&attempt.phase, Phase::Approval { device, .. } if device.id == id),
        );
        if !matches {
            return Ok(false);
        }
        let Some(Attempt {
            expires,
            phase: Phase::Approval { device, reply },
        }) = slot.take()
        else {
            return Ok(false);
        };
        drop(slot);
        if !approve {
            let _ = reply.send(Err(StatusCode::FORBIDDEN));
            return Ok(true);
        }
        let credential = token();
        let grant = Store::open_existing(&self.shared.db, true).and_then(|db| {
            let source = db.grant_sync_device(device.id, &device.name, &digest(&credential))?;
            Ok((db, source))
        });
        let (db, source) = match grant {
            Ok(grant) => grant,
            Err(error) => {
                let _ = reply.send(Err(StatusCode::INTERNAL_SERVER_ERROR));
                return Err(error);
            }
        };
        if Instant::now() >= expires {
            let _ = reply.send(Err(StatusCode::UNAUTHORIZED));
            db.revoke_sync_device(device.id)?;
            return Ok(false);
        }
        if reply
            .send(Ok(Paired {
                device_id: device.id,
                credential,
                source,
            }))
            .is_err()
        {
            db.revoke_sync_device(device.id)?;
            return Ok(false);
        }
        Ok(true)
    }
}

pub fn devices(db: &Store) -> Result<Vec<Device>> {
    Ok(db
        .sync_devices()?
        .into_iter()
        .map(|(id, name)| Device { id, name })
        .collect())
}

pub fn revoke(db: &Store, id: Uuid) -> Result<()> {
    db.revoke_sync_device(id)
}

fn load_or_create_key(path: &Path) -> Result<KeyPair> {
    let parse = |bytes| KeyPair::try_from(bytes).context("read saved collection sharing key");
    match fs::read(path) {
        Ok(bytes) => return parse(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let key = KeyPair::generate()?;
    // NamedTempFile creates a private file, and persist_noclobber keeps the first
    // key if two windows enable sharing together.
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&key.serialize_der())?;
    file.as_file().sync_all()?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(key),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => parse(fs::read(path)?),
        Err(error) => Err(error.error.into()),
    }
}

fn token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn valid_token(token: &str) -> bool {
    token.len() == TOKEN_LENGTH
        && token
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

async fn private_request(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if !matches!(peer.ip(), std::net::IpAddr::V4(ip)
        if ip.is_private() || (shared.ip.is_loopback() && ip.is_loopback()))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairEnvelope {
    protocol: serde_json::Value,
    body: serde_json::Value,
}

async fn pair(
    State(shared): State<Arc<Shared>>,
    request: Result<Json<PairEnvelope>, JsonRejection>,
) -> Result<Json<Message<Paired>>, StatusCode> {
    let Json(request) = request.map_err(|error| match error.status() {
        StatusCode::PAYLOAD_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    })?;
    if serde_json::from_value::<Protocol>(request.protocol).is_err() {
        return Err(StatusCode::CONFLICT);
    }
    let request: PairRequest =
        serde_json::from_value(request.body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let name = request.device_name.trim();
    if name.is_empty()
        || name.chars().count() > 80
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !valid_token(&request.secret) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let (receiver, expires) = {
        let mut slot = shared.attempt()?;
        let Some(attempt) = slot.as_mut() else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        let Phase::Code(expected) = &attempt.phase else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        if !bool::from(digest(&request.secret).ct_eq(expected)) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let (reply, receiver) = oneshot::channel();
        attempt.phase = Phase::Approval {
            device: Device {
                id: Uuid::new_v4(),
                name: name.into(),
            },
            reply,
        };
        (receiver, attempt.expires)
    };
    let reply = tokio::time::timeout_at(expires.into(), receiver)
        .await
        .map_err(|_| StatusCode::UNAUTHORIZED)?
        .unwrap_or_else(|_| {
            Err(if Instant::now() >= expires {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::FORBIDDEN
            })
        })?;
    Ok(Json(Message::new(reply)))
}

async fn source(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
) -> Result<Json<Message<Source>>, StatusCode> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| valid_token(value))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let hash = digest(token);
    let source = tokio::task::spawn_blocking(move || {
        Store::open_existing(&shared.db, false)?.sync_device_source(&hash)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Json(Message::new(source)))
}

#[cfg(test)]
mod tests;
