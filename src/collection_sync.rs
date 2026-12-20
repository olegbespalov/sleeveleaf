//! Collection sync wire types. The scanner's v1 index remains independent.
//! See docs/collection-sync.md for transport, retry and restore semantics.

use crate::catalog::{CardColor, CardType, ManualCard, ManualFinish, Rarity};
use crate::store::MAX_QUANTITY;
use crate::universe::Universe;
use anyhow::{Result, ensure};
use flate2::{Compression, write::GzEncoder};
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use sha2::{Digest, Sha256};
use std::io::Write;
use uuid::Uuid;

pub const MAX_CHUNK_BYTES: usize = 1024 * 1024;

fn canonical_uuid<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
    let text = String::deserialize(deserializer)?;
    let id = Uuid::parse_str(&text).map_err(D::Error::custom)?;
    if id.to_string() != text {
        return Err(D::Error::custom("expected a lowercase hyphenated UUID"));
    }
    Ok(id)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Protocol {
    #[serde(rename = "sleeveleaf.collection/1")]
    V1,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message<T> {
    pub protocol: Protocol,
    pub body: T,
}

impl<T> Message<T> {
    pub fn new(body: T) -> Self {
        Self {
            protocol: Protocol::V1,
            body,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingCode {
    pub endpoint: String,
    pub public_key_sha256: String,
    pub secret: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRequest {
    pub secret: String,
    pub device_name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paired {
    #[serde(deserialize_with = "canonical_uuid")]
    pub device_id: Uuid,
    pub credential: String,
    pub source: Source,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    #[serde(deserialize_with = "canonical_uuid")]
    pub collection_id: Uuid,
    #[serde(deserialize_with = "canonical_uuid")]
    pub generation: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PositionKey {
    pub printing_id: String,
    pub language: String,
    pub finish: ManualFinish,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub key: PositionKey,
    pub revision: String,
    pub group_id: String,
    pub quantity: u32,
    pub in_deck: bool,
    pub name: String,
    pub printed_name: Option<String>,
    pub search_names: Vec<String>,
    pub set: Option<String>,
    pub set_name: Option<String>,
    pub set_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_owned: Option<u32>,
    pub collector_number: Option<String>,
    pub release_year: Option<u16>,
    pub last_added_at: Option<i64>,
    pub location: Option<String>,
    pub reference_art: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery_v1: Option<GalleryFields>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details_v1: Option<CardDetails>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub struct GalleryFields {
    pub types: Vec<CardType>,
    pub colors: Option<Vec<CardColor>>,
    pub rarity: Option<Rarity>,
    pub token: bool,
    pub factions: Vec<String>,
    pub artists: Vec<String>,
    pub universe: Universe,
    pub set_year: Option<u16>,
    pub counts_for_progress: bool,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CardDetails {
    pub faces: Vec<Face>,
    pub rules: Vec<crate::catalog::OracleSection>,
    pub costs: Vec<String>,
    pub artists: Vec<crate::catalog::ArtistCredit>,
    pub keywords: Vec<String>,
    pub mana: Option<serde_json::Number>,
    pub reprints: Vec<String>,
    pub linked: Vec<String>,
    pub decks: Vec<Uuid>,
    pub quote: Option<Quote>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Face {
    pub name: Option<String>,
    pub line: Option<String>,
    pub types: Vec<CardType>,
    pub subtypes: Vec<String>,
    pub power: Option<String>,
    pub toughness: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Quote {
    pub cents: i64,
    pub date: String,
    pub market: String,
    pub currency: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Library {
    pub decks: std::collections::BTreeMap<Uuid, String>,
    pub market: String,
    pub history: Vec<Chunk>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ActivityRecord {
    pub id: i64,
    pub time: String,
    pub undone: bool,
    pub positions: usize,
    pub counts: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub source: Source,
    pub snapshot_id: String,
    pub position_count: u32,
    pub chunks: Vec<Chunk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_v1: Option<Library>,
}

impl Manifest {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.snapshot_id.is_empty()
                && self
                    .snapshot_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "invalid snapshot ID"
        );
        ensure!(
            i32::try_from(self.position_count).is_ok(),
            "too many positions"
        );
        let mut count = 0u32;
        for (index, chunk) in self
            .chunks
            .iter()
            .chain(self.library_v1.iter().flat_map(|l| &l.history))
            .enumerate()
        {
            ensure!(
                (1..=MAX_CHUNK_BYTES).contains(&chunk.bytes),
                "invalid chunk size"
            );
            ensure!(chunk.positions > 0, "empty chunk");
            ensure!(
                chunk.sha256.len() == 64
                    && chunk
                        .sha256
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "invalid digest"
            );
            if index < self.chunks.len() {
                count = count
                    .checked_add(chunk.positions)
                    .ok_or_else(|| anyhow::anyhow!("too many positions"))?;
            }
        }
        ensure!(count == self.position_count, "incomplete manifest");
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub bytes: usize,
    pub positions: u32,
    pub sha256: String,
}

impl Chunk {
    /// Return the manifest entry and its gzip-encoded HTTP response body.
    pub fn encode(rows: &[Position]) -> Result<(Self, Vec<u8>)> {
        Self::encode_json(&serde_json::to_vec(rows)?, u32::try_from(rows.len())?)
    }

    fn encode_json(raw: &[u8], positions: u32) -> Result<(Self, Vec<u8>)> {
        ensure!(positions > 0, "empty chunk");
        ensure!(raw.len() <= MAX_CHUNK_BYTES, "chunk too large");
        let descriptor = Self {
            bytes: raw.len(),
            positions,
            sha256: format!("{:x}", Sha256::digest(raw)),
        };
        let mut writer = GzEncoder::new(Vec::new(), Compression::default());
        writer.write_all(raw)?;
        Ok((descriptor, writer.finish()?))
    }

    /// Check the original bytes before parsing. Re-encoding JSON can change its digest.
    pub fn decode(&self, bytes: &[u8]) -> Result<Vec<Position>> {
        ensure!(
            bytes.len() == self.bytes && bytes.len() <= MAX_CHUNK_BYTES,
            "invalid chunk size"
        );
        ensure!(
            format!("{:x}", Sha256::digest(bytes)) == self.sha256,
            "chunk digest mismatch"
        );
        let positions: Vec<Position> = serde_json::from_slice(bytes)?;
        ensure!(
            self.positions > 0 && u32::try_from(positions.len())? == self.positions,
            "position count mismatch"
        );
        for position in &positions {
            ensure!(
                (1..=MAX_QUANTITY).contains(&position.quantity),
                "invalid quantity"
            );
        }
        Ok(positions)
    }
}

/// A manifest and the exact gzip bodies it describes, independent of the store.
pub struct PreparedSnapshot {
    manifest: Message<Manifest>,
    chunks: Vec<Vec<u8>>,
}

impl PreparedSnapshot {
    pub(crate) fn new(
        source: Source,
        positions: Vec<Position>,
        extension: Option<(Library, Vec<ActivityRecord>)>,
    ) -> Result<Self> {
        let position_count = u32::try_from(positions.len())?;
        let (descriptors, mut chunks) = Self::encode_records(positions)?;
        let library_v1 = if let Some((mut library, activity)) = extension {
            let (history, bodies) = Self::encode_records(activity)?;
            library.history = history;
            chunks.extend(bodies);
            Some(library)
        } else {
            None
        };
        let inventory = (Protocol::V1, &source, position_count, &descriptors);
        let identity = match &library_v1 {
            Some(library) => serde_json::to_vec(&(inventory, library))?,
            None => serde_json::to_vec(&inventory)?,
        };
        let manifest = Manifest {
            source,
            snapshot_id: format!("{:x}", Sha256::digest(identity)),
            position_count,
            chunks: descriptors,
            library_v1,
        };
        manifest.validate()?;
        Ok(Self {
            manifest: Message::new(manifest),
            chunks,
        })
    }

    fn encode_records(records: Vec<impl Serialize>) -> Result<(Vec<Chunk>, Vec<Vec<u8>>)> {
        let mut descriptors = Vec::new();
        let mut chunks = Vec::new();
        let mut raw = vec![b'['];
        let mut row = Vec::new();
        let mut count = 0;
        let mut finish_chunk = |raw: &mut Vec<u8>, count| -> Result<()> {
            raw.push(b']');
            let (descriptor, body) = Chunk::encode_json(raw, count)?;
            descriptors.push(descriptor);
            chunks.push(body);
            raw.truncate(1);
            Ok(())
        };
        for position in records {
            row.clear();
            serde_json::to_writer(&mut row, &position)?;
            ensure!(
                row.len() <= MAX_CHUNK_BYTES - 2,
                "record exceeds chunk limit"
            );
            let separator = usize::from(count > 0);
            if raw.len() + separator + row.len() + 1 > MAX_CHUNK_BYTES {
                finish_chunk(&mut raw, count)?;
                count = 0;
            }
            if count > 0 {
                raw.push(b',');
            }
            raw.extend_from_slice(&row);
            count += 1;
        }
        if count > 0 {
            finish_chunk(&mut raw, count)?;
        }
        Ok((descriptors, chunks))
    }

    pub fn manifest(&self) -> &Message<Manifest> {
        &self.manifest
    }

    pub fn gzip_chunk(&self, index: usize) -> Option<&[u8]> {
        self.chunks.get(index).map(Vec::as_slice)
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub source: Source,
    #[serde(deserialize_with = "canonical_uuid")]
    pub operation_id: Uuid,
    pub change: Change,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Add {
        card: ManualCard,
    },
    SetQuantity {
        key: PositionKey,
        revision: String,
        quantity: u32,
    },
    Remove {
        key: PositionKey,
        revision: String,
    },
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EditReply {
    #[serde(deserialize_with = "canonical_uuid")]
    pub operation_id: Uuid,
    pub outcome: Outcome,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Applied {
        key: PositionKey,
        quantity: u32,
        revision: Option<String>,
    },
    Conflict {
        current: Option<Box<Position>>,
    },
    Restored {
        source: Source,
    },
    Rejected {
        reason: Rejection,
    },
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    OperationIdReused,
    InvalidEdit,
    WrongCollection,
}
