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

// Only derive a larger preview for an owned printing with the same gallery
// image. Re-encoding keeps the original file and its metadata on the desktop.
fn zoom_jpeg(cache: &Path, id: &str, hash: &str) -> Option<Vec<u8>> {
    // read() also validates the printing ID before it can become a file name.
    if read(cache, id)?.0 != hash {
        return None;
    }
    let path = cache.join(format!("{id}.jpg"));
    if path.is_symlink() || !path.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(crate::sources::CARD_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > crate::sources::CARD_IMAGE_BYTES {
        return None;
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut art = reader.decode().ok()?;
    let edge = art.width().max(art.height());
    if edge <= 360 {
        return None;
    }
    if edge > 936 {
        art = art.resize(936, 936, image::imageops::FilterType::Lanczos3);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 94)
        .encode_image(&art)
        .ok()?;
    (jpeg.len() <= MAX_BYTES).then_some(jpeg)
}

pub(super) async fn zoom(
    State(shared): State<Arc<Shared>>,
    RoutePath((id, hash)): RoutePath<(String, String)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let cache = shared.cache.clone();
    let bytes = authorized_read(shared, &headers, move |store, _| {
        if !store.owns_printing(&id)? {
            return Ok(None);
        }
        Ok(zoom_jpeg(&cache, &id, &hash))
    })
    .await?
    .ok_or(StatusCode::NOT_FOUND)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    Ok((
        [
            (header::CONTENT_TYPE.as_str(), "image/jpeg"),
            ("sleeveleaf-zoom-sha256", digest.as_str()),
        ],
        bytes,
    )
        .into_response())
}

// Retain only two complete versions. The existing bounded ID requests are the
// fallback for large first syncs, evicted versions and older peers.
pub(super) struct Version {
    source: Source,
    revision: String,
    hashes: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    source: Source,
    base: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Changes {
    pub source: Source,
    pub version: String,
    pub changes: Option<BTreeMap<String, Option<String>>>,
}

pub(super) async fn changes(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    request: Result<Json<Envelope>, JsonRejection>,
) -> Result<Json<Message<Changes>>, StatusCode> {
    let check: Check = decode(request)?;
    if check.base.len() != 64 || !check.base.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let state = shared.clone();
    let result = authorized_read(shared, &headers, move |store, source| {
        if check.source != source {
            return Ok(None);
        }
        let ids = store.preview_ids()?;
        anyhow::ensure!(ids.len() <= 250_000, "preview index too large");
        let mut hashes = BTreeMap::new();
        let mut digest = Sha256::new();
        for id in ids {
            if let Some((hash, _)) = read(&state.cache, &id) {
                digest.update(format!("{id}:{hash}\n"));
                hashes.insert(id, hash);
            }
        }
        let revision = format!("{digest:x}", digest = digest.finalize());
        let mut versions = state
            .preview_versions
            .lock()
            .map_err(|_| anyhow::anyhow!("preview cache unavailable"))?;
        let delta = if revision == check.base {
            Some(BTreeMap::new())
        } else {
            let previous = versions
                .iter()
                .find(|v| v.source == source && v.revision == check.base);
            let empty = BTreeMap::new();
            let base = previous
                .map(|v| &v.hashes)
                .or_else(|| (check.base == format!("{:x}", Sha256::digest([]))).then_some(&empty));
            base.and_then(|base| {
                let updates = hashes
                    .iter()
                    .filter(|(id, hash)| base.get(*id) != Some(*hash))
                    .map(|(id, hash)| (id.clone(), Some(hash.clone())));
                let removed = base
                    .keys()
                    .filter(|id| !hashes.contains_key(*id))
                    .map(|id| (id.clone(), None));
                let items: BTreeMap<_, _> = updates.chain(removed).take(4097).collect();
                (items.len() <= 4096).then_some(items)
            })
        };
        if !versions
            .iter()
            .any(|v| v.source == source && v.revision == revision)
        {
            if versions.len() >= 2 {
                versions.pop_front();
            }
            versions.push_back(Version {
                source: source.clone(),
                revision: revision.clone(),
                hashes,
            });
        }
        Ok(Some(Changes {
            source,
            version: revision,
            changes: delta,
        }))
    })
    .await?
    .ok_or(StatusCode::GONE)?;
    Ok(Json(Message::new(result)))
}
