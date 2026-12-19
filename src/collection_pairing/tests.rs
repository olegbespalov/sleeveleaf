use super::*;
use crate::{catalog::fixture, receive, store::backup};
use reqwest::Client;
use serde_json::json;
use tokio::task::JoinHandle;

fn client(cert: &[u8]) -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_der(cert)?)
        .timeout(Duration::from_secs(8))
        .build()?)
}

fn listen(db: &Path, lifetime: Duration) -> Result<(Server, Vec<u8>, JoinHandle<io::Result<()>>)> {
    let ip = Ipv4Addr::LOCALHOST;
    let (server, run, cert) =
        Server::from_listener(ip, db.to_path_buf(), TcpListener::bind((ip, 0))?, lifetime)?;
    Ok((server, cert, tokio::spawn(run)))
}

fn request(client: &Client, code: &PairingCode, name: &str) -> reqwest::RequestBuilder {
    client
        .post(format!("{}{PAIR_PATH}", code.endpoint))
        .json(&Message::new(PairRequest {
            secret: code.secret.clone(),
            device_name: name.into(),
        }))
}

async fn pending(server: &Server) -> Result<Device> {
    Ok(tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let Status::Approval(device) = server.status() {
                return device;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?)
}

async fn approve(server: &Server, client: &Client, name: &str) -> Result<Paired> {
    let code = server.new_code()?.body;
    let reply = tokio::spawn(request(client, &code, name).send());
    let device = pending(server).await?;
    assert_eq!(device.name, name);
    assert!(server.decide(device.id, true)?);

    let result: Message<Paired> = reply.await??.error_for_status()?.json().await?;
    assert_eq!(result.body.device_id, device.id);
    assert_ne!(result.body.credential, code.secret);
    Ok(result.body)
}

fn source_request(server: &Server, client: &Client, token: &str) -> reqwest::RequestBuilder {
    client
        .get(format!("{}{SOURCE_PATH}", server.endpoint))
        .bearer_auth(token)
}

#[tokio::test]
async fn pairing_waits_for_consent_and_the_code_is_consumed_on_first_use() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let store = Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let code = server.new_code()?.body;
    let incompatible = client
        .post(format!("{}{PAIR_PATH}", code.endpoint))
        .json(&json!({
            "protocol": "sleeveleaf.collection/2",
            "body": {"secret": code.secret, "device_name": "Phone"}
        }));
    assert_eq!(incompatible.send().await?.status(), StatusCode::CONFLICT);
    assert_eq!(
        request(&client, &code, "Phone\nAnother phone")
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );

    let waiting = tokio::spawn(request(&client, &code, "Phone").send());
    let device = pending(&server).await?;
    assert!(!waiting.is_finished());
    assert!(devices(&store)?.is_empty());
    assert!(!server.decide(Uuid::new_v4(), true)?);
    assert_eq!(
        request(&client, &code, "Phone").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );

    assert!(server.decide(device.id, false)?);
    assert_eq!(waiting.await??.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        request(&client, &code, "Phone").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(devices(&store)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn an_expired_qr_cannot_open_an_approval() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let store = Store::open(&db)?;
    let (server, cert, _) = listen(&db, Duration::from_millis(25))?;
    let code = server.new_code()?.body;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let response = request(&client(&cert)?, &code, "Phone").send().await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(matches!(server.status(), Status::Idle));
    assert!(devices(&store)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn grants_survive_restart_and_can_be_revoked_independently() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let store = Store::open(&db)?;
    let (server, cert, run) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let first = approve(&server, &client, "First phone").await?;
    let second = approve(&server, &client, "Second phone").await?;
    assert_ne!(first.credential, second.credential);
    assert_eq!(first.source, store.sync_source()?);

    let code = server.new_code()?.body;
    let waiting = tokio::spawn(request(&client, &code, "Third phone").send());
    pending(&server).await?;
    drop(server);
    tokio::time::timeout(Duration::from_secs(4), run).await???;
    // The disabled listener might close the connection before sending a rejection.
    if let Ok(response) = waiting.await? {
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    assert!(request(&client, &code, "Third phone").send().await.is_err());
    drop(store);

    let store = Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = self::client(&cert)?;
    let mut new_code = server.new_code()?.body;
    assert_eq!(code.public_key_sha256, new_code.public_key_sha256);
    new_code.secret = code.secret;
    assert_eq!(devices(&store)?.len(), 2);

    let reply: Message<Source> = source_request(&server, &client, &first.credential)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reply.body, first.source);
    assert_eq!(
        request(&client, &new_code, "Third phone")
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    revoke(&store, first.device_id)?;

    assert_eq!(
        source_request(&server, &client, &first.credential)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    source_request(&server, &client, &second.credential)
        .send()
        .await?
        .error_for_status()?;
    let [remaining] = devices(&store)?
        .try_into()
        .ok()
        .context("expected one paired phone")?;
    let remaining: Device = remaining;
    assert_eq!(remaining.id, second.device_id);
    Ok(())
}

#[tokio::test]
async fn backups_never_export_grants_and_restores_keep_local_trust() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let archive = temp.path().join("backup.sleeveleaf-backup");
    backup::export_file(&db, &archive)?;

    let reviewed = backup::ReviewedBackup::from_file(&archive)?;
    reviewed.restore(&db)?;
    let reply: Message<Source> = source_request(&server, &client, &paired.credential)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reply.body.collection_id, paired.source.collection_id);
    assert_ne!(reply.body.generation, paired.source.generation);

    let other = temp.path().join("other.sqlite3");
    let other_store = Store::open(&other)?;
    reviewed.restore(&other)?;
    let (other, other_cert, _) = listen(&other, PAIRING_LIFETIME)?;
    assert_ne!(
        other.new_code()?.body.public_key_sha256,
        server.new_code()?.body.public_key_sha256
    );
    assert!(devices(&other_store)?.is_empty());
    assert_eq!(
        source_request(&other, &self::client(&other_cert)?, &paired.credential)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let archive =
        rusqlite::Connection::open_with_flags(archive, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let contains_grants: bool = archive.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='sync_devices')",
        [],
        |row| row.get(0),
    )?;
    assert!(!contains_grants);
    Ok(())
}

#[tokio::test]
async fn scanner_and_collection_use_separate_routes_and_credentials() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    Store::open(&db)?;
    let (scanner, scanner_cert) =
        receive::start_inner(Ipv4Addr::LOCALHOST, fixture::catalog(), db.clone()).await?;
    let scanner_client = client(&scanner_cert)?;
    let scanner_catalog = format!("{}/v1/catalog", scanner.pairing.endpoint);
    scanner_client
        .get(&scanner_catalog)
        .bearer_auth(&scanner.pairing.token)
        .send()
        .await?
        .error_for_status()?;

    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;

    assert_eq!(
        source_request(&server, &client, &scanner.pairing.token)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let mut code = server.new_code()?.body;
    code.secret = scanner.pairing.token.clone();
    assert_eq!(
        request(&client, &code, "Phone").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        scanner_client
            .get(&scanner_catalog)
            .bearer_auth(&paired.credential)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        scanner_client
            .get(format!("{}{SOURCE_PATH}", scanner.pairing.endpoint))
            .send()
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!("{}/v1/catalog", server.endpoint))
            .send()
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}
