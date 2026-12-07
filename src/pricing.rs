use crate::{
    sources,
    store::{PriceSync, SavedPrices, Store},
};
use anyhow::Result;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PriceSource {
    #[default]
    Cardmarket,
    Scryfall,
}

impl PriceSource {
    pub const ALL: [Self; 2] = [Self::Cardmarket, Self::Scryfall];

    pub fn from_setting(value: &str) -> Self {
        if value == Self::Scryfall.setting() {
            Self::Scryfall
        } else {
            Self::Cardmarket
        }
    }

    pub const fn setting(self) -> &'static str {
        match self {
            Self::Cardmarket => "cardmarket",
            Self::Scryfall => "scryfall",
        }
    }

    pub const fn currency(self) -> &'static str {
        match self {
            Self::Cardmarket => "EUR",
            Self::Scryfall => "USD",
        }
    }

    pub const fn supports_finish(self, finish: &str) -> bool {
        // Keep this non-exhaustive over stored strings for forward compatibility.
        matches!(
            (self, finish.as_bytes()),
            (_, b"nonfoil" | b"foil") | (Self::Scryfall, b"etched")
        )
    }

    pub(crate) const fn attempt_key(self) -> &'static str {
        match self {
            Self::Cardmarket => "last-price-attempt",
            Self::Scryfall => "last-scryfall-price-attempt",
        }
    }

    pub(crate) const fn retry_key(self) -> &'static str {
        match self {
            Self::Cardmarket => "price-retry-not-before",
            Self::Scryfall => "scryfall-price-retry-not-before",
        }
    }

    const fn validator_key(self) -> &'static str {
        match self {
            Self::Cardmarket => "price-guide-etag",
            Self::Scryfall => "scryfall-price-download",
        }
    }
}

pub(crate) enum PriceDownload {
    Cardmarket(sources::PriceSnapshot),
    Scryfall(sources::UsdSnapshot),
}

pub(crate) enum Download {
    Unchanged,
    Updated(PriceDownload, Option<String>),
    RetryLater(i64),
}

#[derive(Clone, Debug)]
pub enum PriceCheck {
    Saved { prices: SavedPrices, changed: bool },
    RetryLater,
}

pub fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or_default()
}

impl PriceSource {
    pub fn reserve(self, db: &mut Store, now: i64, mode: PriceSync) -> Result<bool> {
        db.reserve_provider_sync(self, now, mode)
    }

    pub async fn refresh(self, path: PathBuf) -> Result<Option<PriceCheck>> {
        let validator = tokio::task::spawn_blocking({
            let path = path.clone();
            move || Store::open_existing(&path, false)?.setting(self.validator_key())
        })
        .await??;
        let download = match self {
            Self::Cardmarket => match sources::fetch_prices(validator.as_deref()).await? {
                sources::PriceGuideResponse::Unchanged => Download::Unchanged,
                sources::PriceGuideResponse::Updated(snapshot, validator) => {
                    Download::Updated(PriceDownload::Cardmarket(snapshot), validator)
                }
                sources::PriceGuideResponse::RetryLater(seconds) => Download::RetryLater(seconds),
            },
            Self::Scryfall => sources::fetch_usd_prices(validator.as_deref()).await?,
        };
        tokio::task::spawn_blocking(move || {
            let mut db = Store::open_existing(&path, true)?;
            match download {
                Download::Unchanged if db.price_sync_active(self)? => Ok(Some(PriceCheck::Saved {
                    prices: db.provider_prices(self)?,
                    changed: false,
                })),
                Download::Unchanged => Ok(None),
                Download::Updated(snapshot, validator) => {
                    let prices = match snapshot {
                        PriceDownload::Cardmarket(snapshot) => {
                            db.finish_price_sync(&snapshot, validator.as_deref())?
                        }
                        PriceDownload::Scryfall(snapshot) => {
                            db.finish_usd_sync(&snapshot, validator.as_deref())?
                        }
                    };
                    Ok(prices.map(|prices| PriceCheck::Saved {
                        prices,
                        changed: true,
                    }))
                }
                Download::RetryLater(seconds) => {
                    db.set_setting(
                        self.retry_key(),
                        &unix_seconds().saturating_add(seconds).to_string(),
                    )?;
                    Ok(Some(PriceCheck::RetryLater))
                }
            }
        })
        .await?
    }
}
