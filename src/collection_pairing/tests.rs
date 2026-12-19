use super::*;
use crate::{
    catalog::{ManualCard, fixture},
    collection_sync::Manifest,
    receive,
    store::backup,
};
use flate2::read::GzDecoder;
use reqwest::Client;
use serde_json::json;
use std::io::Read;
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

    let attempt = Edit {
        source: paired.source.clone(),
        operation_id: Uuid::new_v4(),
        change: crate::collection_sync::Change::Add {
            card: ManualCard {
                name: "Paper Bell".into(),
                language: "en".into(),
                quantity: 1,
                ..ManualCard::default()
            },
        },
    };
    assert_eq!(
        client
            .post(format!("{}{EDIT_PATH}", server.endpoint))
            .bearer_auth(&scanner.pairing.token)
            .json(&Message::new(attempt))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(Store::open(&db)?.copies()?.is_empty());
    for path in [
        SOURCE_PATH,
        MANIFEST_PATH,
        "/collection/v1/snapshots/unknown/0",
    ] {
        assert_eq!(
            client
                .get(format!("{}{path}", server.endpoint))
                .bearer_auth(&scanner.pairing.token)
                .send()
                .await?
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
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

#[tokio::test]
async fn authenticated_download_keeps_frozen_chunks_and_handles_empty_and_revoked() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let mut store = Store::open(&db)?;
    let empty_archive = temp.path().join("empty.sleeveleaf-backup");
    backup::export_file(&db, &empty_archive)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let get = |path: &str| {
        client
            .get(format!("{}{path}", server.endpoint))
            .bearer_auth(&paired.credential)
    };
    let manifest = || async {
        let response: Message<Manifest> = get(MANIFEST_PATH)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok::<_, anyhow::Error>(response.body)
    };

    let card = ManualCard {
        name: "Paper Sail".into(),
        language: "de".into(),
        quantity: 1,
        ..ManualCard::default()
    };
    store.add_manual_cards_at(
        Uuid::new_v4(),
        std::slice::from_ref(&card),
        None,
        "Binder B",
    )?;
    let first = manifest().await?;
    assert_eq!(first.source, paired.source);
    assert_eq!(first.position_count, 1);
    assert_eq!(manifest().await?.snapshot_id, first.snapshot_id);

    store.add_manual_cards(Uuid::new_v4(), &[card])?;
    let updated = manifest().await?;
    assert_ne!(updated.snapshot_id, first.snapshot_id);
    let path = format!("/collection/v1/snapshots/{}/0", first.snapshot_id);
    let response = get(&path).send().await?.error_for_status()?;
    assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
    let mut raw = Vec::new();
    GzDecoder::new(response.bytes().await?.as_ref()).read_to_end(&mut raw)?;
    let rows = first.chunks[0].decode(&raw)?;
    assert_eq!(rows[0].name, "Paper Sail");
    assert_eq!(rows[0].quantity, 1);
    assert_eq!(rows[0].location.as_deref(), Some("Binder B"));

    let reviewed = backup::ReviewedBackup::from_file(&empty_archive)?;
    reviewed.restore(&db)?;
    assert_eq!(get(&path).send().await?.status(), StatusCode::GONE);
    let empty = manifest().await?;
    assert_eq!(empty.source.collection_id, first.source.collection_id);
    assert_ne!(empty.source.generation, first.source.generation);
    assert_eq!(empty.position_count, 0);
    assert!(empty.chunks.is_empty());

    revoke(&store, paired.device_id)?;
    assert_eq!(
        get(MANIFEST_PATH).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(get(&path).send().await?.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn phone_edits_are_authenticated_independent_and_replayable() -> Result<()> {
    use crate::collection_sync::{Change, Outcome, Rejection};
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let mut store = Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let send = |token: &str, request: &Edit| {
        client
            .post(format!("{}{EDIT_PATH}", server.endpoint))
            .bearer_auth(token)
            .json(&Message::new(request))
    };
    let post = |request: &Edit| {
        let response = send(&paired.credential, request);
        async move {
            Ok::<_, anyhow::Error>(
                response
                    .send()
                    .await?
                    .error_for_status()?
                    .json::<Message<EditReply>>()
                    .await?
                    .body,
            )
        }
    };
    let edit = |change| Edit {
        source: paired.source.clone(),
        operation_id: Uuid::new_v4(),
        change,
    };
    let mut create = edit(Change::Add {
        card: ManualCard {
            name: "Paper Bell".into(),
            language: "Ancient Greek".into(),
            quantity: 2,
            ..ManualCard::default()
        },
    });
    assert_eq!(
        send(&token(), &create).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    create.source.collection_id = Uuid::new_v4();
    assert!(matches!(
        post(&create).await?.outcome,
        Outcome::Rejected {
            reason: Rejection::WrongCollection
        }
    ));
    create.source = paired.source.clone();
    let first = post(&create).await?;
    assert_eq!(first, post(&create).await?);
    let Outcome::Applied {
        key,
        revision: Some(revision),
        quantity: 2,
    } = first.outcome
    else {
        anyhow::bail!("missing creation receipt")
    };
    assert_eq!(key.language, "ancient greek");
    let remove = edit(Change::Remove {
        key: key.clone(),
        revision: revision.clone(),
    });
    create.change = Change::Remove {
        key: key.clone(),
        revision: revision.clone(),
    };
    assert!(matches!(
        post(&create).await?.outcome,
        Outcome::Rejected {
            reason: Rejection::OperationIdReused
        }
    ));
    for quantity in [0, 1_000_001] {
        assert!(matches!(
            post(&edit(Change::SetQuantity {
                key: key.clone(),
                revision: revision.clone(),
                quantity
            }))
            .await?
            .outcome,
            Outcome::Rejected {
                reason: Rejection::InvalidEdit
            }
        ));
    }
    let increase = edit(Change::SetQuantity {
        key: key.clone(),
        revision,
        quantity: 3,
    });
    drop(
        send(&paired.credential, &increase)
            .send()
            .await?
            .error_for_status()?,
    );
    assert!(
        matches!(post(&remove).await?.outcome,Outcome::Conflict{current:Some(p)} if p.quantity==3 && p.key==key)
    );
    let receipt = post(&increase).await?;
    assert!(matches!(
        receipt.outcome,
        Outcome::Applied { quantity: 3, .. }
    ));
    let history = store.inventory_activity(10)?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].copies, 1);
    assert!(store.undo_latest_addition(history[0].id)?);
    assert_eq!(post(&increase).await?, receipt);
    assert_eq!(store.copies()?[0].quantity, 2);
    let archive = temp.path().join("baseline.sleeveleaf-backup");
    backup::export_file(&db, &archive)?;
    backup::ReviewedBackup::from_file(&archive)?.restore(&db)?;
    assert!(matches!(
        post(&increase).await?.outcome,
        Outcome::Restored { .. }
    ));
    revoke(&store, paired.device_id)?;
    assert_eq!(
        send(&paired.credential, &increase).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}
