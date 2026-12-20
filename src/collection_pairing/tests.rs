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
    let (server, run, cert) = Server::from_listener(
        ip,
        db.to_path_buf(),
        Some(db.with_extension("images")),
        TcpListener::bind((ip, 0))?,
        lifetime,
    )?;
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
async fn authenticated_source_advertises_edit_support_without_changing_the_v1_body() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let response = source_request(&server, &client, &paired.credential)
        .send()
        .await?
        .error_for_status()?;
    assert_eq!(
        response
            .headers()
            .get("Sleeveleaf-Edits")
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        response.json::<Message<Source>>().await?.body,
        paired.source
    );
    Ok(())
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

fn paper_garden(store: &mut Store, db: &Path) -> Result<crate::catalog::Entry> {
    use crate::catalog::{Batch, Entry};
    let mut catalog = fixture::catalog();
    catalog.printings[2].finishes.push("etched".into());
    let foil = Entry {
        printing_id: "de-47a".into(),
        language: "de".into(),
        finish: "foil".into(),
        quantity: 1,
    };
    let etched = Entry {
        finish: "etched".into(),
        ..foil.clone()
    };
    let english = Entry {
        printing_id: "en-47a".into(),
        language: "en".into(),
        finish: "nonfoil".into(),
        quantity: 2,
    };
    store.cache_full_set(catalog.clone())?;
    store.apply(
        &catalog,
        &Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![foil.clone(), etched, english],
        },
    )?;
    store.set_storage_location("demo", "de-47a", "de", "foil", Some("Binder B"))?;
    let directory = db.with_extension("images").join("preview-360");
    fs::create_dir_all(&directory)?;
    image::RgbImage::from_pixel(120, 168, image::Rgb([17, 119, 76]))
        .save(directory.join("de-47a.jpg"))?;
    Ok(foil)
}

#[tokio::test]
async fn preview_changes_include_only_new_changed_or_removed_owned_images() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let mut store = Store::open(&db)?;
    paper_garden(&mut store, &db)?;
    let dir = db.with_extension("images").join("preview-360");
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let url = format!("{}/collection/v1/previews/changes", server.endpoint);
    let request = |base: &str| {
        client
            .post(&url)
            .json(&Message::new(json!({"source":paired.source,"base":base})))
    };
    let empty = format!("{:x}", Sha256::digest([]));
    assert_eq!(
        request(&empty).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    let get = async |base: &str| -> Result<previews::Changes> {
        Ok(request(base)
            .bearer_auth(&paired.credential)
            .send()
            .await?
            .error_for_status()?
            .json::<Message<previews::Changes>>()
            .await?
            .body)
    };
    fs::copy(dir.join("de-47a.jpg"), dir.join("ja-47a.jpg"))?;
    let first = get(&empty).await?;
    let entries = first.changes.context("expected initial preview")?;
    assert_eq!(entries.len(), 1);
    let hash = entries["de-47a"].as_ref().context("missing preview")?;
    assert_eq!(
        first.version,
        format!("{:x}", Sha256::digest(format!("de-47a:{hash}\n")))
    );
    assert_eq!(get(&first.version).await?.changes, Some(Default::default()));
    fs::copy(dir.join("de-47a.jpg"), dir.join("en-47a.jpg"))?;
    let second = get(&first.version).await?;
    assert_eq!(
        second.changes,
        Some([("en-47a".into(), Some(hash.clone()))].into())
    );
    fs::remove_file(dir.join("de-47a.jpg"))?;
    image::RgbImage::new(32, 32).save(dir.join("en-47a.jpg"))?;
    let delta = get(&second.version)
        .await?
        .changes
        .context("expected delta")?;
    assert_eq!(delta["de-47a"], None);
    assert_ne!(delta["en-47a"].as_ref(), Some(hash));
    assert!(get(&"a".repeat(64)).await?.changes.is_none());
    revoke(&store, paired.device_id)?;
    assert_eq!(
        request(&empty)
            .bearer_auth(&paired.credential)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

#[tokio::test]
async fn previews_require_current_ownership_the_right_digest_and_a_valid_grant() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let mut store = Store::open(&db)?;
    let foil = paper_garden(&mut store, &db)?;
    let dir = db.with_extension("images").join("preview-360");
    let art = fs::read(dir.join("de-47a.jpg"))?;
    fs::write(dir.join("ja-47a.jpg"), &art)?;
    let hash = format!("{:x}", Sha256::digest(&art));
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let index = || {
        client
            .post(format!("{}/collection/v1/previews", server.endpoint))
            .json(&Message::new(
                json!({"source":paired.source,"ids":["de-47a","ja-47a","en-47a","../outside"]}),
            ))
    };
    assert_eq!(index().send().await?.status(), StatusCode::UNAUTHORIZED);
    let response: Message<previews::Index> = index()
        .bearer_auth(&paired.credential)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(response.body.hashes.len(), 1);
    assert_eq!(response.body.hashes["de-47a"], hash);
    let get = |id: &str| {
        client
            .get(format!(
                "{}/collection/v1/previews/{id}/{hash}",
                server.endpoint
            ))
            .bearer_auth(&paired.credential)
    };
    assert_eq!(get("de-47a").send().await?.bytes().await?.as_ref(), art);
    assert_eq!(get("ja-47a").send().await?.status(), StatusCode::NOT_FOUND);
    fs::write(dir.join("de-47a.jpg"), b"damaged")?;
    assert_eq!(get("de-47a").send().await?.status(), StatusCode::NOT_FOUND);
    fs::write(dir.join("de-47a.jpg"), &art)?;
    store.adjust_quantity(&foil, false)?;
    // The German etched copy still owns this printing.
    assert_eq!(get("de-47a").send().await?.status(), StatusCode::OK);
    store.adjust_quantity(
        &crate::catalog::Entry {
            finish: "etched".into(),
            ..foil
        },
        false,
    )?;
    assert_eq!(get("de-47a").send().await?.status(), StatusCode::NOT_FOUND);
    revoke(&store, paired.device_id)?;
    assert_eq!(
        get("de-47a").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

#[tokio::test]
async fn zoom_requires_an_owned_matching_preview_and_serves_a_bounded_derivative() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let mut store = Store::open(&db)?;
    paper_garden(&mut store, &db)?;
    let cache = db.with_extension("images");
    let preview = fs::read(cache.join("preview-360/de-47a.jpg"))?;
    let hash = format!("{:x}", Sha256::digest(&preview));
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let client = client(&cert)?;
    let paired = approve(&server, &client, "Phone").await?;
    let get = |id: &str| {
        client.get(format!(
            "{}/collection/v1/zoom/{id}/{hash}",
            server.endpoint
        ))
    };
    let fetch = |id: &str| get(id).bearer_auth(&paired.credential).send();
    assert_eq!(
        get("de-47a").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(fetch("de-47a").await?.status(), StatusCode::NOT_FOUND);
    let original = cache.join("de-47a.jpg");
    image::RgbImage::from_pixel(750, 1000, image::Rgb([17, 119, 76])).save(&original)?;
    fs::copy(&original, cache.join("ja-47a.jpg"))?;
    fs::write(cache.join("preview-360/ja-47a.jpg"), &preview)?;
    assert_eq!(fetch("ja-47a").await?.status(), StatusCode::NOT_FOUND);
    let response = fetch("de-47a").await?.error_for_status()?;
    let digest = response
        .headers()
        .get("sleeveleaf-zoom-sha256")
        .context("image digest")?
        .to_owned();
    let bytes = response.bytes().await?;
    assert_eq!(digest, format!("{:x}", Sha256::digest(&bytes)));
    let decoded = image::load_from_memory(&bytes)?;
    assert_eq!((decoded.width(), decoded.height()), (702, 936));
    fs::write(cache.join("preview-360/de-47a.jpg"), b"changed")?;
    assert_eq!(fetch("de-47a").await?.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
#[ignore = "requires AgentPhone and a private LAN; see docs/development.md"]
async fn agentphone_collection_fixture() -> Result<()> {
    use crate::decks::{DeckEdit, DeckPosition};
    let root = PathBuf::from(std::env::var("SLEEVELEAF_PAIR_TEST_DIR")?);
    let db = root.join("collection.sqlite3");
    ensure!(!db.exists(), "use an empty test directory");
    let mut store = Store::open(&db)?;
    let foil = paper_garden(&mut store, &db)?;
    image::RgbImage::from_pixel(488, 680, image::Rgb([17, 119, 76]))
        .save(db.with_extension("images").join("de-47a.jpg"))?;
    let names = ["Dawn", "Dusk"];
    for name in names {
        let deck = store.create_deck(name)?;
        store.edit_deck(
            deck.id,
            &DeckEdit::Attach {
                positions: vec![DeckPosition::from(&foil)],
            },
        )?;
    }
    let ip = receive::private_addresses()
        .first()
        .copied()
        .context("missing private IPv4 address")?;
    let (original, _, _task) = listen(&db, PAIRING_LIFETIME)?;
    let (moved, run, _) = Server::from_listener(
        ip,
        db.clone(),
        Some(db.with_extension("images")),
        TcpListener::bind((ip, 0))?,
        PAIRING_LIFETIME,
    )?;
    let _moved_task = tokio::spawn(run);
    let scanner = Arc::new(receive::start(ip, fixture::catalog(), db.clone()).await?);
    original.offer_scanner(&scanner)?;
    moved.offer_scanner(&scanner)?;
    let mut code = original.new_code()?;
    code.body.endpoint = code.body.endpoint.replace("127.0.0.1", "10.0.2.2");
    let parameters = json!({"code":code,"moved":moved.endpoint});
    fs::write(root.join("config.tmp"), serde_json::to_vec(&parameters)?)?;
    fs::rename(root.join("config.tmp"), root.join("config.json"))?;
    let deadline = Instant::now() + PAIRING_LIFETIME;
    loop {
        if let Status::Approval(device) = original.status() {
            ensure!(original.decide(device.id, true)?, "approval failed");
            break;
        }
        ensure!(Instant::now() < deadline, "no pairing request");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Wait for the first snapshot before taking the original listener offline.
    while original
        .shared
        .snapshots
        .lock()
        .map_err(|_| anyhow::anyhow!("snapshot lock"))?
        .is_empty()
    {
        ensure!(Instant::now() < deadline, "no initial download");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop(original);
    let mut verified_increase = false;
    while Instant::now() < deadline {
        let owned = store.copies()?;
        let amount = owned
            .iter()
            .find(|row| row.printing_id == foil.printing_id && row.finish == "foil")
            .map(|x| x.quantity);
        if amount == Some(2) && !verified_increase {
            for name in names {
                ensure!(
                    store.deck_named(name)?.entries[0].quantity == 2,
                    "wrong deck count"
                );
            }
            verified_increase = true;
        }
        if root.join("test-complete").exists() {
            ensure!(
                verified_increase && amount.is_none(),
                "missing increment or removal"
            );
            for name in names {
                ensure!(
                    store.deck_named(name)?.entries.is_empty(),
                    "stale deck link"
                );
            }
            ensure!(
                owned.len() == 3
                    && owned
                        .iter()
                        .any(|e| e.finish == "etched" && e.quantity == 1)
                    && owned.iter().any(|e| e.language == "en" && e.quantity == 2)
                    && owned.iter().any(|e| e.language == "ja" && e.quantity == 2),
                "wrong remaining variants"
            );
            let history = store.inventory_activity(10)?;
            ensure!(
                history.iter().map(|b| b.copies).collect::<Vec<_>>() == [2, 1, 4],
                "duplicate Activity"
            );
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    anyhow::bail!("AgentPhone test timed out")
}

#[tokio::test]
async fn one_phone_grant_opens_only_the_active_set_even_with_collection_sharing_off() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("collection.sqlite3");
    let store = Store::open(&db)?;
    let (server, cert, _) = listen(&db, PAIRING_LIFETIME)?;
    let phone = approve(&server, &client(&cert)?, "Phone").await?;
    let ip = Ipv4Addr::LOCALHOST;
    let (limited, run, cert) = Server::from_listener(
        ip,
        db.clone(),
        None,
        TcpListener::bind((ip, 0))?,
        PAIRING_LIFETIME,
    )?;
    let _task = tokio::spawn(run);
    let peer = client(&cert)?;
    let request = |path: &str| {
        peer.get(format!("{}{path}", limited.endpoint))
            .bearer_auth(&phone.credential)
    };
    assert_eq!(
        request(SCANNER_PATH).send().await?.status(),
        StatusCode::NO_CONTENT
    );
    let (session, scanner_cert) = receive::start_inner(ip, fixture::catalog(), db.clone()).await?;
    let session = Arc::new(session);
    limited.offer_scanner(&session)?;
    let unavailable = request(SOURCE_PATH).send().await?;
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(unavailable.bytes().await?.is_empty());
    for path in [MANIFEST_PATH, "/v1/catalog"] {
        assert_eq!(request(path).send().await?.status(), StatusCode::NOT_FOUND);
    }
    for path in [PAIR_PATH, EDIT_PATH] {
        assert_eq!(
            peer.post(format!("{}{path}", limited.endpoint))
                .send()
                .await?
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let grant = request(SCANNER_PATH)
        .send()
        .await?
        .error_for_status()?
        .json::<Message<ScannerSession>>()
        .await?
        .body;
    assert_eq!(grant.source, phone.source);
    assert_eq!(grant.set, fixture::catalog().code);
    let index: serde_json::Value = client(&scanner_cert)?
        .get(format!("{}/v1/catalog", grant.session.endpoint))
        .bearer_auth(&grant.session.token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(index["code"], grant.set);
    assert_eq!(
        peer.get(format!("{}{SCANNER_PATH}", limited.endpoint))
            .bearer_auth(grant.session.token)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    server.offer_scanner(&session)?;
    drop(session);
    assert_eq!(
        request(SCANNER_PATH).send().await?.status(),
        StatusCode::NO_CONTENT
    );
    revoke(&store, phone.device_id)?;
    assert_eq!(
        request(SCANNER_PATH).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}
