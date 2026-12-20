use crate::{
    catalog::{Batch, Catalog},
    store::{Receipt, Store, activity::AdditionSource},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use axum_server::{
    Handle,
    tls_rustls::{RustlsConfig, from_tcp_rustls},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pairing {
    pub version: u8,
    pub endpoint: String,
    pub fingerprint: String,
    pub token: String,
}

#[derive(Clone)]
struct Receiver {
    catalog: Arc<Catalog>,
    db: PathBuf,
    token: Arc<str>,
    changed: Arc<AtomicBool>,
    expires: Instant,
}

// Keep the v1 response independent of fields added to the desktop catalog.
#[derive(Serialize)]
struct ScanIndex {
    code: String,
    name: String,
    printings: Vec<ScanPrinting>,
}

#[derive(Serialize)]
struct ScanPrinting {
    id: String,
    number: String,
    name: String,
    printed_name: Option<String>,
    lang: String,
    finishes: Vec<String>,
}

impl From<&Catalog> for ScanIndex {
    fn from(catalog: &Catalog) -> Self {
        Self {
            code: catalog.code.clone(),
            name: catalog.name.clone(),
            printings: catalog
                .printings
                .iter()
                .map(|p| ScanPrinting {
                    id: p.id.clone(),
                    number: p.number.clone(),
                    name: p.name.clone(),
                    printed_name: p.printed_name.clone(),
                    lang: p.lang.clone(),
                    finishes: p.finishes.clone(),
                })
                .collect(),
        }
    }
}

pub struct Session {
    ip: Ipv4Addr,
    pub(crate) db: PathBuf,
    pub set: String,
    pub pairing: Pairing,
    expires: Instant,
    changed: Arc<AtomicBool>,
    handle: Handle,
}

impl Session {
    pub fn address(&self) -> Ipv4Addr {
        self.ip
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.expires
    }
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.handle.shutdown();
    }
}

pub fn private_addresses() -> Vec<Ipv4Addr> {
    let mut list: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| match a.ip() {
            std::net::IpAddr::V4(ip) if ip.is_private() && !a.is_loopback() => Some(ip),
            _ => None,
        })
        .collect();
    // Prefer the source address the OS would normally use for private IPv4.
    let preferred = std::net::UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| {
        s.connect("192.168.0.1:9").ok()?;
        s.local_addr().ok().and_then(|a| match a.ip() {
            std::net::IpAddr::V4(v) => Some(v),
            _ => None,
        })
    });
    list.sort_unstable_by_key(|a| (Some(*a) != preferred, *a));
    list.dedup();
    list
}

pub async fn start(ip: Ipv4Addr, catalog: Catalog, db: PathBuf) -> Result<Session> {
    ensure!(ip.is_private(), "receiver needs a private address");
    let (session, _) = start_inner(ip, catalog, db).await?;
    Ok(session)
}

pub(crate) async fn start_inner(
    ip: Ipv4Addr,
    mut catalog: Catalog,
    db: PathBuf,
) -> Result<(Session, Vec<u8>)> {
    // User-entered printings are not part of the scanner's reference set.
    catalog.printings.retain(|p| !p.is_manual());
    let socket = TcpListener::bind(SocketAddrV4::new(ip, 0))?;
    socket.set_nonblocking(true)?;
    let address = socket.local_addr()?;
    let certified = rcgen::generate_simple_self_signed(vec![ip.to_string()])?;
    let cert = certified.cert.der().to_vec();
    let fingerprint: String = Sha256::digest(&cert)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // The HTTP client may already have installed the same TLS provider.
    #[expect(deprecated, reason = "Keep the ring provider selected for desktop TLS")]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls =
        RustlsConfig::from_der(vec![cert.clone()], certified.key_pair.serialize_der()).await?;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let expires = Instant::now() + TIMEOUT;
    let changed = Arc::new(AtomicBool::new(false));
    let set = catalog.code.clone();
    let state = Receiver {
        catalog: Arc::new(catalog),
        db: db.clone(),
        token: Arc::from(token.as_str()),
        expires,
        changed: changed.clone(),
    };
    let app = Router::new()
        .route("/v1/catalog", get(catalog_index))
        .route("/v1/batches", post(submit_batch))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(state);
    let handle = Handle::new();
    let shutdown = handle.clone();
    tokio::spawn(async move {
        let run = from_tcp_rustls(socket, tls)
            .handle(shutdown.clone())
            .serve(app.into_make_service());
        tokio::select! {
            _ = run => {}
            _ = tokio::time::sleep(TIMEOUT) => shutdown.shutdown(),
        }
    });
    let pairing = Pairing {
        version: 1,
        endpoint: format!("https://{address}"),
        fingerprint,
        token,
    };
    Ok((
        Session {
            ip,
            db,
            set,
            pairing,
            expires,
            changed,
            handle,
        },
        cert,
    ))
}

fn authorize(state: &Receiver, headers: &HeaderMap) -> Result<(), StatusCode> {
    let supplied = headers
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let valid = supplied.is_some_and(|s| {
        // Compare equal-length tokens without branching on matching prefixes.
        s.len() == state.token.len()
            && s.bytes()
                .zip(state.token.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    });
    if Instant::now() >= state.expires || !valid {
        Err(StatusCode::UNAUTHORIZED)
    } else {
        Ok(())
    }
}

async fn catalog_index(
    State(state): State<Receiver>,
    headers: HeaderMap,
) -> Result<Json<ScanIndex>, StatusCode> {
    authorize(&state, &headers)?;
    Ok(Json(ScanIndex::from(state.catalog.as_ref())))
}

#[derive(Serialize, Deserialize)]
struct Acknowledgement {
    batch_id: uuid::Uuid,
    duplicate: bool,
}

async fn submit_batch(
    State(state): State<Receiver>,
    headers: HeaderMap,
    Json(batch): Json<Batch>,
) -> Result<Json<Acknowledgement>, StatusCode> {
    authorize(&state, &headers)?;
    let id = batch.id;
    let changed = state.changed.clone();
    let task = tokio::task::spawn_blocking(move || -> Result<Receipt> {
        Store::open(&state.db)
            .context("open receiving database")?
            .with_addition_source(AdditionSource::Android)
            .apply(&state.catalog, &batch)
    });
    match task.await {
        Ok(Ok(receipt)) => {
            if receipt == Receipt::Added {
                changed.store(true, Ordering::Release);
            }
            Ok(Json(Acknowledgement {
                batch_id: id,
                duplicate: receipt == Receipt::Duplicate,
            }))
        }
        Ok(Err(_)) => Err(StatusCode::UNPROCESSABLE_ENTITY),
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Entry, ManualCard, PartKind, RelatedPart, fixture};
    use serde_json::json;

    #[tokio::test]
    async fn undoing_an_android_batch_keeps_its_retry_acknowledgement() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db = temp.path().join("collection.sqlite3");
        let catalog = fixture::catalog();
        let mut store = Store::open(&db)?;
        store.cache_full_set(catalog.clone())?;
        let batch = Batch {
            id: uuid::Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![Entry {
                printing_id: "ja-47a".into(),
                language: "ja".into(),
                finish: "foil".into(),
                quantity: 3,
            }],
        };
        let receiver = Receiver {
            catalog: Arc::new(catalog),
            db,
            token: Arc::from("test-token"),
            changed: Arc::new(AtomicBool::new(false)),
            expires: Instant::now() + TIMEOUT,
        };
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-token".parse()?);
        let send = || async {
            submit_batch(
                State(receiver.clone()),
                headers.clone(),
                Json(batch.clone()),
            )
            .await
            .map_err(|status| anyhow::anyhow!("unexpected scanner response: {status}"))
        };

        assert!(!send().await?.0.duplicate);
        let history = store.inventory_activity(10)?;
        let [addition] = history.as_slice() else {
            anyhow::bail!("expected one Android batch");
        };
        assert_eq!(
            (addition.source, addition.copies),
            (AdditionSource::Android, 3)
        );
        assert!(store.undo_latest_addition(addition.id)?);
        assert!(send().await?.0.duplicate);
        assert!(store.copies()?.is_empty());
        let history = store.inventory_activity(10)?;
        assert_eq!(history.len(), 1);
        assert!(history[0].undone);
        Ok(())
    }

    #[tokio::test]
    async fn scanner_v1_catalog_only_sends_fields_read_by_android() -> Result<()> {
        let mut catalog = fixture::catalog();
        catalog.printings.truncate(1);
        catalog.printings[0].related_parts = Some(vec![RelatedPart {
            id: uuid::Uuid::nil(),
            component: PartKind::Token,
        }]);
        let p = &catalog.printings[0];
        let expected = json!({
            "code": catalog.code,
            "name": catalog.name,
            "printings": [{
                "id": p.id,
                "number": p.number,
                "name": p.name,
                "printed_name": p.printed_name,
                "lang": p.lang,
                "finishes": p.finishes,
            }]
        });
        let receiver = Receiver {
            catalog: Arc::new(catalog),
            db: PathBuf::new(),
            token: Arc::from("test-token"),
            changed: Arc::new(AtomicBool::new(false)),
            expires: Instant::now() + TIMEOUT,
        };
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-token".parse()?);

        let Json(index) = catalog_index(State(receiver), headers)
            .await
            .map_err(|status| anyhow::anyhow!("unexpected scanner response: {status}"))?;
        assert_eq!(serde_json::to_value(index)?, expected);
        Ok(())
    }

    #[test]
    fn scan_index_uses_set_catalog_not_manually_entered_cards() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let tmp = tempfile::tempdir()?;
                let db = tmp.path().join("receive.sqlite3");
                let mut store = Store::open(&db)?;
                let official = fixture::catalog();
                store.cache_full_set(official.clone())?;
                store.add_manual_cards(
                    uuid::Uuid::new_v4(),
                    &[ManualCard {
                        name: "Local Card".into(),
                        set: Some(official.code.clone()),
                        language: "en".into(),
                        quantity: 1,
                        ..ManualCard::default()
                    }],
                )?;
                let local = store
                    .catalog()?
                    .ok_or_else(|| anyhow::anyhow!("set not saved"))?;
                assert_eq!(local.printings.len(), official.printings.len() + 1);
                let (session, cert) = start_inner(Ipv4Addr::LOCALHOST, local, db).await?;
                let index: serde_json::Value = reqwest::Client::builder()
                    .add_root_certificate(reqwest::Certificate::from_der(&cert)?)
                    .timeout(Duration::from_secs(5))
                    .build()?
                    .get(format!("{}/v1/catalog", session.pairing.endpoint))
                    .bearer_auth(&session.pairing.token)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                let ids: Vec<_> = index["printings"]
                    .as_array()
                    .context("missing scan printings")?
                    .iter()
                    .filter_map(|p| p["id"].as_str())
                    .collect();
                let expected: Vec<_> = official.printings.iter().map(|p| p.id.as_str()).collect();
                assert_eq!(ids, expected);
                Ok(())
            })
    }

    #[test]
    fn secure_local_transfer_checks_token_and_retry() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let tmp = tempfile::tempdir()?;
                let db = tmp.path().join("receive.sqlite3");
                let example = fixture::catalog();
                Store::open(&db)?.cache_full_set(example.clone())?;
                let (session, cert) = start_inner(Ipv4Addr::LOCALHOST, example, db.clone()).await?;
                let client = reqwest::Client::builder()
                    .add_root_certificate(reqwest::Certificate::from_der(&cert)?)
                    .timeout(Duration::from_secs(5))
                    .build()?;
                let index = format!("{}/v1/catalog", session.pairing.endpoint);
                assert_eq!(
                    client.get(&index).send().await?.status(),
                    StatusCode::UNAUTHORIZED
                );
                let found: serde_json::Value = client
                    .get(&index)
                    .bearer_auth(&session.pairing.token)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                let posted = Batch {
                    id: uuid::Uuid::new_v4(),
                    set: found["code"]
                        .as_str()
                        .context("missing scan set code")?
                        .into(),
                    entries: vec![Entry {
                        printing_id: "ja-47a".into(),
                        language: "ja".into(),
                        finish: "foil".into(),
                        quantity: 3,
                    }],
                };
                // The receiver commits before sending the reply. Simulate a
                // client losing that reply and pairing again before it retries.
                let reply = client
                    .post(format!("{}/v1/batches", session.pairing.endpoint))
                    .bearer_auth(&session.pairing.token)
                    .json(&posted)
                    .send()
                    .await?
                    .error_for_status()?;
                drop(reply);
                assert!(session.take_changed());
                drop(session);
                let (session, cert) =
                    start_inner(Ipv4Addr::LOCALHOST, fixture::catalog(), db.clone()).await?;
                let client = reqwest::Client::builder()
                    .add_root_certificate(reqwest::Certificate::from_der(&cert)?)
                    .timeout(Duration::from_secs(5))
                    .build()?;
                let ack: Acknowledgement = client
                    .post(format!("{}/v1/batches", session.pairing.endpoint))
                    .bearer_auth(&session.pairing.token)
                    .json(&posted)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                assert_eq!(ack.batch_id, posted.id);
                assert!(ack.duplicate);
                assert_eq!(Store::open(&db)?.copies()?, posted.entries);
                Ok(())
            })
    }

    #[test]
    #[ignore = "requires a paired Android instrumentation run on the local network"]
    fn agentphone_receive_fixture() -> Result<()> {
        let root = PathBuf::from(std::env::var("SLEEVELEAF_PAIR_TEST_DIR")?);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let db = root.join("fixture.sqlite3");
                let catalog = fixture::catalog();
                Store::open(&db)?.cache_full_set(catalog.clone())?;
                let ip = private_addresses()
                    .first()
                    .copied()
                    .context("missing private IPv4 address")?;
                let session = start(ip, catalog, db.clone()).await?;
                std::fs::write(
                    root.join("pair.json"),
                    serde_json::to_string(&session.pairing)?,
                )?;
                let deadline = Instant::now() + Duration::from_secs(90);
                while Instant::now() < deadline {
                    if root.join("test-complete").is_file() {
                        let entries = Store::open(&db)?.copies()?;
                        ensure!(
                            entries.len() == 1 && entries[0].quantity == 2,
                            "incorrect receipt"
                        );
                        ensure!(
                            entries[0].language == "ja" && entries[0].finish == "foil",
                            "copy attributes changed"
                        );
                        return Ok(());
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                anyhow::bail!("Android test did not finish")
            })
    }
}
