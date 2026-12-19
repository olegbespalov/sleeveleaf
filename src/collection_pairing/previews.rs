use super::{Envelope, Shared, authorized_read, decode};
use crate::collection_sync::{Message, Source};
use axum::{
    Json,
    extract::{Path as RoutePath, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::Read, path::Path, sync::Arc};

const MAX_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    source: Source,
    ids: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Index {
    pub source: Source,
    pub hashes: BTreeMap<String, String>,
}

fn read(cache: &Path, id: &str) -> Option<(String, Vec<u8>)> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    // Only the two locally generated JPEG sizes. Never read an original or
    // follow a link out of the preview directory.
    for directory in ["preview-360", "preview-160"] {
        let dir = cache.join(directory);
        let path = dir.join(format!("{id}.jpg"));
        if dir.is_symlink() || path.is_symlink() || !path.is_file() {
            continue;
        }
        let mut bytes = Vec::new();
        if fs::File::open(path)
            .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .is_err()
            || bytes.len() > MAX_BYTES
            || !bytes.starts_with(&[0xff, 0xd8, 0xff])
        {
            continue;
        }
        return Some((format!("{:x}", Sha256::digest(&bytes)), bytes));
    }
    None
}

pub(super) async fn index(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    request: Result<Json<Envelope>, JsonRejection>,
) -> Result<Json<Message<Index>>, StatusCode> {
    let query: Query = decode(request)?;
    if query.ids.len() > 64 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let cache = shared.cache.clone();
    let result = authorized_read(shared, &headers, move |store, source| {
        if query.source != source {
            return Ok(None);
        }
        let mut hashes = BTreeMap::new();
        for id in query.ids {
            if store.owns_printing(&id)?
                && let Some((hash, _)) = read(&cache, &id)
            {
                hashes.insert(id, hash);
            }
        }
        Ok(Some(Index { source, hashes }))
    })
    .await?
    .ok_or(StatusCode::GONE)?;
    Ok(Json(Message::new(result)))
}

pub(super) async fn image(
    State(shared): State<Arc<Shared>>,
    RoutePath((id, hash)): RoutePath<(String, String)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let cache = shared.cache.clone();
    let bytes = authorized_read(shared, &headers, move |store, _| {
        if !store.owns_printing(&id)? {
            return Ok(None);
        }
        Ok(read(&cache, &id)
            .filter(|(digest, _)| digest == &hash)
            .map(|(_, data)| data))
    })
    .await?
    .ok_or(StatusCode::NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], bytes))
}
