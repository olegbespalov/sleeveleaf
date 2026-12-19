use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sleeveleaf::{catalog::ManualFinish, collection_sync::*};
use std::{collections::BTreeMap, io::Read};

const PAIRING: &str = include_str!("../fixtures/collection-sync/pairing.json");
const MANIFEST: &str = include_str!("../fixtures/collection-sync/manifest.json");
const EDITS: &str = include_str!("../fixtures/collection-sync/edits.json");
const CHUNKS: [&[u8]; 2] = [
    include_bytes!("../fixtures/collection-sync/chunk-0.json"),
    include_bytes!("../fixtures/collection-sync/chunk-1.json"),
];

fn message<T: DeserializeOwned + Serialize>(data: &Value) -> serde_json::Result<T> {
    let decoded: Message<T> = serde_json::from_value(data.clone())?;
    assert_eq!(serde_json::to_value(&decoded)?, *data);
    Ok(decoded.body)
}

fn manifest() -> serde_json::Result<Manifest> {
    message(&serde_json::from_str(MANIFEST)?)
}

#[test]
fn pairing_binds_the_download_to_the_approved_collection() -> anyhow::Result<()> {
    let data: Value = serde_json::from_str(PAIRING)?;
    let code = message::<PairingCode>(&data["qr"])?;
    let request = message::<PairRequest>(&data["request"])?;
    let approved = message::<Paired>(&data["approved"])?;
    assert!(request.secret == code.secret);
    assert!(approved.credential != code.secret);
    assert_eq!(approved.source, manifest()?.source);
    assert!(serde_json::from_value::<sleeveleaf::receive::Pairing>(data["qr"].clone()).is_err());
    let scanner = json!({
        "version": 1, "endpoint": code.endpoint,
        "fingerprint": code.public_key_sha256, "token": code.secret
    });
    assert!(serde_json::from_value::<Message<PairingCode>>(scanner).is_err());
    Ok(())
}

#[test]
fn all_protocol_uuids_require_lowercase_hyphenated_text() -> anyhow::Result<()> {
    let cases: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("../fixtures/collection-sync/uuids.json"))?;
    let pairing: Value = serde_json::from_str(PAIRING)?;
    let edits: Value = serde_json::from_str(EDITS)?;
    for (group, valid) in [("valid", true), ("invalid", false)] {
        for id in &cases[group] {
            let mut paired = pairing["approved"]["body"].clone();
            paired["device_id"] = json!(id);
            assert_eq!(
                serde_json::from_value::<Paired>(paired).is_ok(),
                valid,
                "device {id}"
            );
            for field in ["collection_id", "generation"] {
                let mut source = pairing["approved"]["body"]["source"].clone();
                source[field] = json!(id);
                assert_eq!(
                    serde_json::from_value::<Source>(source).is_ok(),
                    valid,
                    "{field} {id}"
                );
            }
            let mut edit = edits["increase"]["request"]["body"].clone();
            edit["operation_id"] = json!(id);
            assert_eq!(
                serde_json::from_value::<Edit>(edit).is_ok(),
                valid,
                "edit {id}"
            );
            let mut reply = edits["increase"]["reply"]["body"].clone();
            reply["operation_id"] = json!(id);
            assert_eq!(
                serde_json::from_value::<EditReply>(reply).is_ok(),
                valid,
                "reply {id}"
            );
        }
    }
    Ok(())
}

#[test]
fn incompatible_protocols_are_rejected_even_with_a_known_body() {
    let mut data: Value = serde_json::from_str(MANIFEST).unwrap();
    data["protocol"] = json!("sleeveleaf.collection/2");
    assert!(serde_json::from_value::<Message<Manifest>>(data).is_err());
}

#[test]
fn snapshot_ids_must_fit_one_path_segment_even_for_empty_snapshots() -> anyhow::Result<()> {
    let cases: BTreeMap<String, Vec<String>> = serde_json::from_str(include_str!(
        "../fixtures/collection-sync/snapshot-ids.json"
    ))?;
    let mut empty = Manifest {
        position_count: 0,
        chunks: Vec::new(),
        ..manifest()?
    };
    for (group, valid) in [("valid", true), ("invalid", false)] {
        for id in &cases[group] {
            empty.snapshot_id = id.clone();
            assert_eq!(empty.validate().is_ok(), valid, "snapshot ID {id:?}");
        }
    }
    Ok(())
}

#[test]
fn inventory_keys_survive_gallery_grouping() -> anyhow::Result<()> {
    let manifest = manifest()?;
    manifest.validate().unwrap();
    assert_eq!(manifest.chunks.len(), CHUNKS.len());
    let positions: Vec<_> = manifest
        .chunks
        .iter()
        .zip(CHUNKS)
        .flat_map(|(chunk, bytes)| {
            let rows = chunk.decode(bytes).unwrap();
            assert_eq!(
                serde_json::to_value(&rows).unwrap(),
                serde_json::from_slice::<Value>(bytes).unwrap()
            );
            rows
        })
        .collect();
    let garden: Vec<_> = positions
        .iter()
        .filter(|p| p.set.as_deref() == Some("grd"))
        .collect();
    assert!(
        garden
            .iter()
            .all(|p| p.collector_number.as_deref() == Some("7a")
                && p.set_size == Some(10)
                && p.set_owned == Some(1)
                && p.group_id == garden[0].group_id)
    );
    let variants: BTreeMap<_, _> = garden
        .iter()
        .map(|p| {
            (
                (p.key.language.as_str(), p.key.finish.key()),
                (p.quantity, p.location.as_deref()),
            )
        })
        .collect();
    assert_eq!(variants[&("en", "nonfoil")], (2, Some("Box A")));
    assert_eq!(variants[&("de", "foil")], (1, Some("Binder B")));
    assert_eq!(variants[&("de", "etched")], (1, Some("Binder C")));

    let river: Vec<_> = positions
        .iter()
        .filter(|p| p.set.as_deref() == Some("rvr"))
        .collect();
    assert_eq!(river[0].group_id, river[1].group_id);
    assert_ne!(river[0].group_id, garden[0].group_id);
    assert_ne!(river[0].key, river[1].key);
    assert!(river.iter().all(|p| p.key.language == "ancient greek"
        && p.reference_art
        && p.set_owned == Some(1)
        && p.set_size.is_none()));
    let manual: Vec<_> = positions
        .iter()
        .filter(|p| p.collector_number.is_none() && p.set.is_none())
        .collect();
    assert_ne!(manual[0].group_id, manual[1].group_id);
    assert_ne!(manual[0].key, manual[1].key);
    Ok(())
}

#[test]
fn gzip_metadata_describes_the_uncompressed_bytes() -> anyhow::Result<()> {
    let positions = manifest()?.chunks[0].decode(CHUNKS[0])?;
    let (descriptor, compressed) = Chunk::encode(&positions)?;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(compressed.as_slice()).read_to_end(&mut raw)?;
    assert_eq!(descriptor.decode(&raw)?, positions);
    Ok(())
}

#[test]
fn interrupted_or_corrupt_data_cannot_pass_as_a_complete_snapshot() -> anyhow::Result<()> {
    let mut manifest = manifest()?;
    let mut last = manifest.chunks.pop().unwrap();
    assert!(manifest.validate().is_err());
    let bytes = CHUNKS[1];
    assert!(last.decode(&bytes[..bytes.len() - 1]).is_err());
    let mut corrupt = bytes.to_vec();
    corrupt[0] = b' ';
    assert!(last.decode(&corrupt).is_err());
    last.bytes = MAX_CHUNK_BYTES + 1;
    manifest.chunks.push(last);
    assert!(manifest.validate().is_err());
    manifest.chunks.clear();
    manifest.position_count = 0;
    manifest.validate().unwrap();
    Ok(())
}

#[test]
fn receipts_and_conflicts_are_bound_to_the_original_operation() -> anyhow::Result<()> {
    let examples: BTreeMap<String, Value> = serde_json::from_str(EDITS)?;
    let mut edits = BTreeMap::new();
    let source = manifest()?.source;
    for (name, exchange) in examples {
        let edit = message::<Edit>(&exchange["request"])?;
        let reply = message::<EditReply>(&exchange["reply"])?;
        assert_eq!(edit.operation_id, reply.operation_id);
        assert_eq!(edit.source, source);
        edits.insert(name, (edit, reply.outcome));
    }
    let (original, receipt) = &edits["increase"];
    assert_eq!(edits["retry"], edits["increase"]);
    assert_eq!(edits["reused_id"].0.operation_id, original.operation_id);
    assert_ne!(edits["reused_id"].0.change, original.change);
    assert_eq!(
        edits["reused_id"].1,
        Outcome::Rejected {
            reason: Rejection::OperationIdReused
        }
    );
    let (stale, conflict) = &edits["stale_delete"];
    let Change::Remove { key, revision } = &stale.change else {
        panic!("expected removal")
    };
    let Outcome::Conflict {
        current: Some(current),
    } = conflict
    else {
        panic!("expected current position")
    };
    assert_eq!(key, &current.key);
    assert_ne!(revision, &current.revision);
    assert_eq!(current.quantity, 3);
    assert_eq!(
        receipt,
        &Outcome::Applied {
            key: key.clone(),
            quantity: 3,
            revision: Some(current.revision.clone())
        }
    );
    assert_eq!(edits["missing"].1, Outcome::Conflict { current: None });
    let Outcome::Restored { source } = &edits["restored"].1 else {
        panic!("expected restore")
    };
    assert_eq!(source.collection_id, original.source.collection_id);
    assert_ne!(source.generation, original.source.generation);
    assert!(
        matches!(&edits["removed"].1, Outcome::Applied { key, quantity: 0, revision: None }
            if key.finish == ManualFinish::Foil)
    );
    assert!(matches!(&edits["manual"].0.change, Change::Add { card }
            if card.set.is_none() && card.collector_number.is_none()));
    Ok(())
}
