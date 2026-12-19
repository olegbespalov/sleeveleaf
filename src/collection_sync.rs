//! Collection sync wire types. The scanner's v1 index remains independent.
//! See docs/collection-sync.md for transport, retry and restore semantics.

use crate::catalog::{ManualCard, ManualFinish};
use crate::store::MAX_QUANTITY;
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
    pub collector_number: Option<String>,
    pub release_year: Option<u16>,
    pub last_added_at: Option<i64>,
    pub location: Option<String>,
    pub reference_art: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub source: Source,
    pub snapshot_id: String,
    pub position_count: u32,
    pub chunks: Vec<Chunk>,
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
        for chunk in &self.chunks {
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
            count = count
                .checked_add(chunk.positions)
                .ok_or_else(|| anyhow::anyhow!("too many positions"))?;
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
        ensure!(!rows.is_empty(), "empty chunk");
        let raw = serde_json::to_vec(rows)?;
        ensure!(raw.len() <= MAX_CHUNK_BYTES, "chunk too large");
        let descriptor = Self {
            bytes: raw.len(),
            positions: u32::try_from(rows.len())?,
            sha256: format!("{:x}", Sha256::digest(&raw)),
        };
        let mut writer = GzEncoder::new(Vec::new(), Compression::default());
        writer.write_all(&raw)?;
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
