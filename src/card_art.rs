use crate::Message;
use iced::{Task, widget::image::Handle};
use image::{DynamicImage, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType};
use sleeveleaf::{catalog::Printing, sources};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const LOCAL_LIMIT: usize = 8;
const DOWNLOAD_LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Size {
    Thumb,
    Gallery,
    Original,
}

impl Size {
    fn edge(self) -> Option<u32> {
        match self {
            Self::Thumb => Some(160),
            Self::Gallery => Some(360),
            Self::Original => None,
        }
    }
}

pub(super) struct Request {
    id: String,
    url: String,
    size: Size,
    online: bool,
}

impl Request {
    pub fn new(printing: &Printing, size: Size, online: bool) -> Option<Self> {
        Some(Self {
            id: printing.id.clone(),
            url: printing.image.clone()?,
            size,
            online,
        })
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Key(pub(super) String, pub(super) Size);

impl Key {
    fn original_path(&self, cache: &Path) -> PathBuf {
        cache.join(format!("{}.jpg", self.0))
    }

    fn preview_path(&self, cache: &Path) -> Option<PathBuf> {
        Some(
            cache
                .join(format!("preview-{}", self.1.edge()?))
                .join(format!("{}.jpg", self.0)),
        )
    }
}

#[derive(Clone, Debug)]
pub(super) enum Event {
    Local(Key, Option<Handle>),
    Download(Key, Option<Handle>),
}

#[derive(Default)]
pub(super) struct Cache {
    images: HashMap<Size, HashMap<String, Handle>>,
    reading: HashSet<Key>,
    missing: HashSet<Key>,
    pub(super) downloading: HashSet<String>,
    attempted: HashSet<String>,
    failed: HashSet<String>,
}

impl Cache {
    pub fn get(&self, id: &str, size: Size) -> Option<&Handle> {
        self.images.get(&size)?.get(id)
    }

    pub fn unavailable(&self, id: &str) -> bool {
        self.failed.contains(id)
    }

    pub(super) fn insert(&mut self, key: Key, handle: Handle) {
        self.images.entry(key.1).or_default().insert(key.0, handle);
    }

    pub fn complete(&mut self, event: Event) {
        match event {
            Event::Local(key, handle) => {
                self.reading.remove(&key);
                if let Some(handle) = handle {
                    self.insert(key, handle);
                } else {
                    self.missing.insert(key);
                }
            }
            Event::Download(key, handle) => {
                self.downloading.remove(&key.0);
                if let Some(handle) = handle {
                    // This printing can now supply any of the other local sizes.
                    self.missing.retain(|missing| missing.0 != key.0);
                    self.insert(key, handle);
                } else {
                    self.failed.insert(key.0);
                }
            }
        }
    }

    pub fn load(&mut self, cache: &Path, requests: Vec<Request>) -> Task<Message> {
        // Keep the images in the current view, even on explicitly expanded pages.
        // Drop stale decoded handles when the recent working set grows large.
        if self.images.values().map(HashMap::len).sum::<usize>() > 128 {
            let wanted: HashSet<_> = requests.iter().map(|r| (r.id.as_str(), r.size)).collect();
            for (size, images) in &mut self.images {
                images.retain(|id, _| wanted.contains(&(id.as_str(), *size)));
            }
        }
        let mut tasks = Vec::new();
        for Request {
            id,
            url,
            size,
            online,
        } in requests
        {
            if self.get(&id, size).is_some()
                || self.downloading.contains(&id)
                || Uuid::try_parse(&id).is_err()
            {
                continue;
            }
            let key = Key(id.clone(), size);
            if !self.missing.contains(&key) {
                if self.reading.len() < LOCAL_LIMIT && self.reading.insert(key.clone()) {
                    let cache = cache.to_owned();
                    tasks.push(Task::perform(
                        local_image(cache, key.clone()),
                        move |handle| Message::Art(Event::Local(key, handle)),
                    ));
                }
            } else if online
                && self.downloading.len() < DOWNLOAD_LIMIT
                && !self.reading.iter().any(|reading| reading.0 == id)
                && self.attempted.insert(id.clone())
            {
                self.downloading.insert(id);
                tasks.push(Task::perform(
                    download(cache.to_owned(), key.clone(), url),
                    move |handle| Message::Art(Event::Download(key, handle)),
                ));
            }
        }
        Task::batch(tasks)
    }
}

async fn local_image(cache: PathBuf, key: Key) -> Option<Handle> {
    tokio::task::spawn_blocking(move || {
        if let Some(preview) = key.preview_path(&cache)
            && let Some(image) = read_image(&preview)
        {
            return Some(handle(image));
        }
        let image = read_image(&key.original_path(&cache))?;
        Some(make_variant(&cache, &key, image))
    })
    .await
    .ok()?
}

async fn download(cache: PathBuf, key: Key, url: String) -> Option<Handle> {
    let bytes = sources::download_card_image(url).await.ok()?;
    tokio::task::spawn_blocking(move || {
        let image = decode(&bytes)?;
        save(&key.original_path(&cache), |file| {
            std::io::Write::write_all(file, &bytes)
        });
        Some(make_variant(&cache, &key, image))
    })
    .await
    .ok()?
}

fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn read_image(path: &Path) -> Option<DynamicImage> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(sources::CARD_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= sources::CARD_IMAGE_BYTES).then(|| decode(&bytes))?
}

fn make_variant(cache: &Path, key: &Key, image: DynamicImage) -> Handle {
    let (Some(edge), Some(path)) = (key.1.edge(), key.preview_path(cache)) else {
        return handle(image);
    };
    let image = if image.width().max(image.height()) > edge {
        image.resize(edge, edge, FilterType::Triangle)
    } else {
        image
    };
    save(&path, |file| {
        JpegEncoder::new_with_quality(file, 88).encode_image(&image)
    });
    handle(image)
}

fn handle(image: DynamicImage) -> Handle {
    let rgba = image.into_rgba8();
    Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

fn save<E>(path: &Path, write: impl FnOnce(&mut File) -> Result<(), E>) {
    if let Some(dir) = path.parent()
        && fs::create_dir_all(dir).is_ok()
        && let Ok(mut temp) = tempfile::NamedTempFile::new_in(dir)
        && write(temp.as_file_mut()).is_ok()
    {
        let _ = temp.persist(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_jpeg_provides_three_sizes_and_previews_survive_offline() -> anyhow::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        let cache = tempfile::tempdir()?;
        let id = Uuid::new_v4().to_string();
        let original = Key(id.clone(), Size::Original).original_path(cache.path());
        image::RgbImage::from_pixel(488, 680, image::Rgb([30, 120, 55])).save(&original)?;
        let original_bytes = fs::read(&original)?;
        let load = |size| runtime.block_on(local_image(cache.path().into(), Key(id.clone(), size)));
        for (size, width, height) in [
            (Size::Thumb, 115, 160),
            (Size::Gallery, 258, 360),
            (Size::Original, 488, 680),
        ] {
            assert!(
                matches!(load(size), Some(Handle::Rgba { width: w, height: h, .. }) if (w, h) == (width, height))
            );
        }
        assert_eq!(fs::read(&original)?, original_bytes);
        fs::remove_file(original)?;
        assert!(load(Size::Original).is_none());
        assert!(load(Size::Gallery).is_some());
        assert!(load(Size::Thumb).is_some());
        Ok(())
    }

    #[test]
    fn local_reads_are_not_blocked_by_downloads_and_offline_misses_do_not_download() {
        let mut art = Cache::default();
        let dir = Path::new("unused-test-cache");
        let request = |id, size, online| Request {
            id,
            size,
            online,
            url: "https://cards.scryfall.io/test.jpg".into(),
        };
        let id = || Uuid::new_v4().to_string();
        let slow: Vec<_> = (0..DOWNLOAD_LIMIT).map(|_| id()).collect();
        for printing in &slow {
            art.complete(Event::Local(Key(printing.clone(), Size::Gallery), None));
        }
        let _ = art.load(
            dir,
            slow.iter()
                .map(|p| request(p.clone(), Size::Gallery, true))
                .collect(),
        );
        assert_eq!(art.downloading.len(), DOWNLOAD_LIMIT);

        let cached = Key(id(), Size::Gallery);
        let _ = art.load(dir, vec![request(cached.0.clone(), cached.1, true)]);
        assert!(art.reading.contains(&cached));
        art.complete(Event::Local(
            cached.clone(),
            Some(Handle::from_rgba(1, 1, vec![0; 4])),
        ));
        assert!(art.get(&cached.0, Size::Gallery).is_some());

        let thumb = Key(id(), Size::Thumb);
        art.complete(Event::Download(Key(slow[0].clone(), Size::Gallery), None));
        art.complete(Event::Local(thumb.clone(), None));
        let _ = art.load(dir, vec![request(thumb.0.clone(), thumb.1, false)]);
        assert!(!art.downloading.contains(&thumb.0));
        let _ = art.load(dir, vec![request(thumb.0.clone(), thumb.1, true)]);
        assert!(art.downloading.contains(&thumb.0));
    }
}
