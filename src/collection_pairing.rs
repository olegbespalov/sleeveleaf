//! Desktop collection sharing. The scanner owns a separate listener and trust.
mod discovery;
mod previews;

use crate::{
    collection_sync::{
        Edit, EditReply, Message, PairRequest, Paired, PairingCode, PreparedSnapshot, Protocol,
        Source,
    },
    receive,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, Path as RoutePath, Request, State, rejection::JsonRejection,
    },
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
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;
use uuid::Uuid;

const PORT: u16 = 8766;
const PAIRING_LIFETIME: Duration = Duration::from_secs(120);
const TOKEN_LENGTH: usize = 64;
const PAIR_PATH: &str = "/collection/v1/pair";
const EDIT_PATH: &str = "/collection/v1/edits";
const SCANNER_PATH: &str = "/collection/v1/scanner";
const SOURCE_PATH: &str = "/collection/v1/source";
const MANIFEST_PATH: &str = "/collection/v1/manifest";
const SNAPSHOT_PATH: &str = "/collection/v1/snapshots/{id}/{index}";
const SNAPSHOT_LIFETIME: Duration = Duration::from_secs(10 * 60);
const MAX_SERVED_SNAPSHOTS: usize = 2;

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
    cache: PathBuf,
    scanner: Mutex<Weak<receive::Session>>,
    attempt: Mutex<Option<Attempt>>,
    snapshots: Mutex<VecDeque<(Instant, PreparedSnapshot)>>,
    preview_versions: Mutex<VecDeque<previews::Version>>,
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

    fn snapshots(
        &self,
    ) -> Result<MutexGuard<'_, VecDeque<(Instant, PreparedSnapshot)>>, StatusCode> {
        let mut snapshots = self
            .snapshots
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        snapshots.retain(|(expires, _)| Instant::now() < *expires);
        Ok(snapshots)
    }
}

pub struct Server {
    pub id: Uuid,
    pub endpoint: String,
    public_key_sha256: String,
    shared: Arc<Shared>,
    handle: Handle,
    _advertisement: Option<discovery::Advertisement>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.shutdown();
        self.cancel();
    }
}

impl Server {
    pub fn bind(
        ip: Ipv4Addr,
        db: PathBuf,
        cache: PathBuf,
    ) -> Result<(Self, impl Future<Output = io::Result<()>>)> {
        Self::bind_routes(ip, db, Some(cache))
    }

    /// Receiving alone must not enable collection downloads, edits or new pairings.
    pub fn scanner_only(
        ip: Ipv4Addr,
        db: PathBuf,
    ) -> Result<(Self, impl Future<Output = io::Result<()>>)> {
        Self::bind_routes(ip, db, None)
    }

    pub fn address(&self) -> Ipv4Addr {
        self.shared.ip
    }

    pub fn offer_scanner(&self, session: &Arc<receive::Session>) -> Result<()> {
        ensure!(session.db == self.shared.db, "wrong scanner collection");
        *self
            .shared
            .scanner
            .lock()
            .map_err(|_| anyhow::anyhow!("scanner unavailable"))? = Arc::downgrade(session);
        Ok(())
    }

    fn bind_routes(
        ip: Ipv4Addr,
        db: PathBuf,
        cache: Option<PathBuf>,
    ) -> Result<(Self, impl Future<Output = io::Result<()>>)> {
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
        let (server, run, _) = Self::from_listener(ip, db, cache, socket, PAIRING_LIFETIME)?;
        Ok((server, run))
    }

    fn from_listener(
        ip: Ipv4Addr,
        db: PathBuf,
        cache: Option<PathBuf>,
        socket: TcpListener,
        pairing_lifetime: Duration,
    ) -> Result<(Self, impl Future<Output = io::Result<()>> + use<>, Vec<u8>)> {
        socket.set_nonblocking(true)?;
        let endpoint = format!("https://{}", socket.local_addr()?);
        let key = load_or_create_key(&db.with_extension("sync-key"))?;
        let public_key_sha256 = format!("{:x}", Sha256::digest(key.public_key_der()));
        // The certificate matches the current address. Its key survives an address change.
        let hosts = vec![ip.to_string()];
        // The emulator sees the host loopback interface as 10.0.2.2.
        #[cfg(test)]
        let hosts = if ip.is_loopback() {
            vec![ip.to_string(), "10.0.2.2".into()]
        } else {
            hosts
        };
        let cert = CertificateParams::new(hosts)?.self_signed(&key)?;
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
        let sharing = cache.is_some();
        let shared = Arc::new(Shared {
            db,
            cache: cache.unwrap_or_default(),
            scanner: Mutex::default(),
            attempt: Mutex::new(None),
            snapshots: Mutex::new(VecDeque::new()),
            preview_versions: Mutex::new(VecDeque::new()),
            pairing_lifetime,
            ip,
        });
        let app = Router::new().route(SCANNER_PATH, get(scanner_session));
        let app = if sharing {
            app.route("/collection/v1/previews", post(previews::index))
                .route("/collection/v1/previews/changes", post(previews::changes))
                .route("/collection/v1/previews/{id}/{hash}", get(previews::image))
                .route("/collection/v1/zoom/{id}/{hash}", get(previews::zoom))
                .route(PAIR_PATH, post(pair))
                .route(SOURCE_PATH, get(source))
                .route(EDIT_PATH, post(edit))
                .route(MANIFEST_PATH, get(manifest))
                .route(SNAPSHOT_PATH, get(snapshot_chunk))
        } else {
            // Sync probes the same address. Signal sharing is off without
            // returning collection data or suggesting an incompatible desktop.
            app.route(
                SOURCE_PATH,
                get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
            )
        };
        let app = app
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
            _advertisement: discovery::Advertisement::start(ip, socket.local_addr()?.port()),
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
struct Envelope {
    protocol: serde_json::Value,
    body: serde_json::Value,
}

fn decode<T: serde::de::DeserializeOwned>(
    request: Result<Json<Envelope>, JsonRejection>,
) -> Result<T, StatusCode> {
    let Json(request) = request.map_err(|error| match error.status() {
        StatusCode::PAYLOAD_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    })?;
    if serde_json::from_value::<Protocol>(request.protocol).is_err() {
        return Err(StatusCode::CONFLICT);
    }
    serde_json::from_value(request.body).map_err(|_| StatusCode::BAD_REQUEST)
}

fn credential(headers: &HeaderMap) -> Result<[u8; 32], StatusCode> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| valid_token(value))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(digest(token))
}

async fn edit(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    request: Result<Json<Envelope>, JsonRejection>,
) -> Result<Json<Message<EditReply>>, StatusCode> {
    let hash = credential(&headers)?;
    let edit: Edit = decode(request)?;
    tokio::task::spawn_blocking(move || {
        Store::open_existing(&shared.db, true)
            .and_then(|store| store.apply_sync_edit(&hash, edit))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map(|reply| Json(Message::new(reply)))
            .ok_or(StatusCode::UNAUTHORIZED)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn pair(
    State(shared): State<Arc<Shared>>,
    request: Result<Json<Envelope>, JsonRejection>,
) -> Result<Json<Message<Paired>>, StatusCode> {
    let request: PairRequest = decode(request)?;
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

#[derive(Serialize, Deserialize)]
struct ScannerSession {
    source: Source,
    set: String,
    session: receive::Pairing,
}

async fn scanner_session(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
) -> Result<Json<Message<ScannerSession>>, StatusCode> {
    let source = authorized_read(shared.clone(), &headers, |_, source| Ok(source)).await?;
    let receiver = shared
        .scanner
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .upgrade()
        .filter(|session| !session.expired())
        .ok_or(StatusCode::NO_CONTENT)?;
    Ok(Json(Message::new(ScannerSession {
        source,
        set: receiver.set.clone(),
        session: receiver.pairing.clone(),
    })))
}

async fn source(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let source = authorized_read(shared, &headers, |_, source| Ok(source)).await?;
    Ok((
        [
            ("Sleeveleaf-Edits", "1"),
            ("Sleeveleaf-Preview-Changes", "1"),
            ("Sleeveleaf-Zoom", "1"),
        ],
        Json(Message::new(source)),
    )
        .into_response())
}

async fn manifest(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let gallery = headers.get("Sleeveleaf-Gallery").is_some_and(|v| v == "1");
    let library = headers.get("Sleeveleaf-Library").is_some_and(|v| v == "1");
    let snapshot = authorized_read(shared.clone(), &headers, move |db, _| {
        if library {
            db.prepare_library_snapshot()
        } else {
            db.prepare_sync_snapshot(gallery)
        }
    })
    .await?;
    // Recheck because preparation may overlap with revocation or a restore.
    let source = authorized_read(shared.clone(), &headers, |_, source| Ok(source)).await?;
    let body = &snapshot.manifest().body;
    if source != body.source {
        return Err(StatusCode::GONE);
    }
    let response = Json(snapshot.manifest()).into_response();
    let mut snapshots = shared.snapshots()?;
    snapshots.retain(|(_, existing)| existing.manifest().body.snapshot_id != body.snapshot_id);
    if snapshots.len() == MAX_SERVED_SNAPSHOTS {
        snapshots.pop_front();
    }
    snapshots.push_back((Instant::now() + SNAPSHOT_LIFETIME, snapshot));
    Ok(response)
}

async fn snapshot_chunk(
    State(shared): State<Arc<Shared>>,
    RoutePath((id, index)): RoutePath<(String, usize)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let source = authorized_read(shared.clone(), &headers, |_, source| Ok(source)).await?;
    let snapshots = shared.snapshots()?;
    let snapshot = snapshots
        .iter()
        .map(|(_, snapshot)| snapshot)
        .find(|snapshot| {
            let body = &snapshot.manifest().body;
            body.source == source && body.snapshot_id == id
        })
        .ok_or(StatusCode::GONE)?;
    let chunk = snapshot
        .gzip_chunk(index)
        .ok_or(StatusCode::NOT_FOUND)?
        .to_vec();
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CONTENT_ENCODING, "gzip"),
        ],
        chunk,
    ))
}

async fn authorized_read<T: Send + 'static>(
    shared: Arc<Shared>,
    headers: &HeaderMap,
    read: impl FnOnce(&Store, Source) -> Result<T> + Send + 'static,
) -> Result<T, StatusCode> {
    let hash = credential(headers)?;
    tokio::task::spawn_blocking(move || {
        let store = Store::open_existing(&shared.db, false)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let source = store
            .sync_device_source(&hash)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::UNAUTHORIZED)?;
        read(&store, source).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests;
