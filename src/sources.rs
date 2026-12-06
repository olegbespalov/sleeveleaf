use crate::catalog::{Catalog, Printing};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const SCRYFALL: &str = "https://api.scryfall.com/cards/search";
const CARDMARKET: &str =
    "https://downloads.s3.cardmarket.com/productCatalog/priceGuide/price_guide_1.json";
const MAX_PAGES: usize = 80;

fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!(
            "Sleeveleaf/",
            env!("CARGO_PKG_VERSION"),
            " (MTG collection album)"
        ))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(35))
        .build()?)
}

fn trusted(url: &Url, host: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
}

async fn read_bounded(mut response: reqwest::Response, cap: usize) -> Result<Vec<u8>> {
    ensure!(
        response.content_length().is_none_or(|n| n <= cap as u64),
        "oversized response"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= cap, "oversized response");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct SearchPage {
    data: Vec<Card>,
    has_more: bool,
    next_page: Option<String>,
}

#[derive(Deserialize)]
struct Card {
    id: String,
    set: String,
    set_name: String,
    name: String,
    printed_name: Option<String>,
    collector_number: String,
    lang: String,
    games: Vec<String>,
    finishes: Vec<String>,
    cardmarket_id: Option<u64>,
    image_uris: Option<Images>,
    #[serde(default)]
    card_faces: Vec<Face>,
}

#[derive(Deserialize)]
struct Images {
    normal: Option<String>,
}

#[derive(Deserialize)]
struct Face {
    image_uris: Option<Images>,
}

pub async fn fetch_catalog(input: String) -> Result<Catalog> {
    let code = input.trim().to_ascii_lowercase();
    ensure!(
        (2..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric()),
        "invalid set code"
    );
    let req = client()?;
    let mut url = Url::parse(SCRYFALL)?;
    url.query_pairs_mut()
        .append_pair("q", &format!("e:{code} game:paper lang:any"))
        .append_pair("unique", "prints")
        .append_pair("include_multilingual", "true")
        .append_pair("include_variations", "true")
        .append_pair("order", "set");
    let mut ids = HashSet::new();
    let mut printings = Vec::new();
    let mut name = None;
    for page in 0..MAX_PAGES {
        if page > 0 {
            tokio::time::sleep(Duration::from_millis(650)).await;
        }
        ensure!(
            trusted(&url, "api.scryfall.com") && url.path() == "/cards/search",
            "invalid catalog page"
        );
        let response = req
            .get(url.clone())
            .header("Accept", "application/json")
            .send()
            .await?
            .error_for_status()?;
        ensure!(
            trusted(response.url(), "api.scryfall.com"),
            "unexpected catalog source"
        );
        let result: SearchPage = serde_json::from_slice(&read_bounded(response, 8_000_000).await?)?;
        for c in result.data {
            if c.set != code || !c.games.iter().any(|g| g == "paper") || !ids.insert(c.id.clone()) {
                continue;
            }
            name.get_or_insert(c.set_name);
            let image = c
                .image_uris
                .or_else(|| c.card_faces.into_iter().find_map(|f| f.image_uris))
                .and_then(|i| i.normal)
                .filter(|s| Url::parse(s).is_ok_and(|u| trusted(&u, "cards.scryfall.io")));
            printings.push(Printing {
                id: c.id,
                set: c.set,
                number: c.collector_number,
                name: c.name,
                printed_name: c.printed_name,
                lang: c.lang,
                finishes: c.finishes,
                image,
                marketplace_id: c.cardmarket_id,
            });
        }
        if !result.has_more {
            let name = name.context("no paper printings for this set")?;
            resolve_market_ids(&mut printings);
            return Ok(Catalog {
                code,
                name,
                printings,
            });
        }
        url = Url::parse(&result.next_page.context("incomplete catalog")?)?;
    }
    anyhow::bail!("catalog exceeds page limit")
}

fn resolve_market_ids(printings: &mut [Printing]) {
    // Some localized API objects omit an ID. Only borrow an ID when all known
    // versions with the same set, collector number and canonical name agree.
    let mut candidates = HashMap::<(String, String, String), HashSet<u64>>::new();
    let key = |p: &Printing| (p.set.clone(), p.number.clone(), p.name.clone());
    for p in printings.iter() {
        if let Some(id) = p.marketplace_id {
            candidates.entry(key(p)).or_default().insert(id);
        }
    }
    for p in printings.iter_mut() {
        if p.marketplace_id.is_none()
            && let Some(ids) = candidates.get(&key(p)).filter(|ids| ids.len() == 1)
        {
            p.marketplace_id = ids.iter().next().copied();
        }
    }
}

pub async fn fetch_image(url: String, path: std::path::PathBuf) -> Result<Vec<u8>> {
    let _parsed = Url::parse(&url)
        .ok()
        .filter(|u| trusted(u, "cards.scryfall.io"))
        .context("invalid image source")?;
    if let Ok(bytes) = std::fs::read(&path)
        && bytes.len() <= 2_000_000
    {
        return Ok(bytes);
    }
    let response = client()?
        .get(url)
        .header("Accept", "image/*")
        .send()
        .await?
        .error_for_status()?;
    ensure!(
        trusted(response.url(), "cards.scryfall.io"),
        "unexpected image source"
    );
    ensure!(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| s.starts_with("image/")),
        "not an image"
    );
    let bytes = read_bounded(response, 2_000_000).await?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{}.partial", uuid::Uuid::new_v4()));
        std::fs::write(&tmp, &bytes)?;
        if std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(tmp);
        }
    }
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Guide {
    created_at: String,
    price_guides: Vec<GuideItem>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuideItem {
    id_product: u64,
    trend: Option<f64>,
    #[serde(rename = "trend-foil")]
    foil: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PriceSnapshot {
    pub date: String,
    pub quotes: Vec<Quote>,
}
#[derive(Debug, Clone)]
pub struct Quote {
    pub id: u64,
    pub finish: &'static str,
    pub cents: i64,
}

pub async fn fetch_prices(ids: HashSet<u64>) -> Result<PriceSnapshot> {
    ensure!(!ids.is_empty(), "no mapped products");
    let response = client()?
        .get(CARDMARKET)
        .header("Accept", "application/json")
        .send()
        .await?
        .error_for_status()?;
    ensure!(
        trusted(response.url(), "downloads.s3.cardmarket.com"),
        "unexpected price guide source"
    );
    parse_guide(&read_bounded(response, 55_000_000).await?, &ids)
}

fn parse_guide(bytes: &[u8], ids: &HashSet<u64>) -> Result<PriceSnapshot> {
    let guide: Guide = serde_json::from_slice(bytes)?;
    let date = guide
        .created_at
        .get(..10)
        .filter(|s| {
            s.as_bytes().iter().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    *b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        })
        .context("invalid price guide date")?
        .to_owned();
    ensure!(!guide.price_guides.is_empty(), "empty price guide");
    let mut quotes = vec![];
    for p in guide
        .price_guides
        .into_iter()
        .filter(|p| ids.contains(&p.id_product))
    {
        for (finish, raw) in [("nonfoil", p.trend), ("foil", p.foil)] {
            if let Some(raw) = raw.filter(|v| v.is_finite() && *v >= 0.01 && *v <= 100_000_000.0) {
                quotes.push(Quote {
                    id: p.id_product,
                    finish,
                    cents: (raw * 100.0).round() as i64,
                });
            }
        }
    }
    Ok(PriceSnapshot { date, quotes })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guide_has_distinct_finishes_and_no_implicit_zero_price() {
        let data = br#"{"createdAt":"2026-01-02T00:00:00+0100","priceGuides":[
          {"idProduct":19,"trend":1.19,"trend-foil":4.05},
          {"idProduct":22,"trend":0,"trend-foil":null},
          {"idProduct":23,"trend":90,"trend-foil":10}
        ]}"#;
        let s = parse_guide(data, &HashSet::from([19, 22])).unwrap();
        assert_eq!(s.date, "2026-01-02");
        assert_eq!(
            s.quotes
                .iter()
                .map(|q| (q.id, q.finish, q.cents))
                .collect::<Vec<_>>(),
            vec![(19, "nonfoil", 119), (19, "foil", 405)]
        );
    }

    #[test]
    #[ignore = "reads the live public sources"]
    fn public_sources_smoke() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let c = fetch_catalog("dsk".into()).await.unwrap();
                let ids = c
                    .printings
                    .iter()
                    .filter_map(|p| p.marketplace_id)
                    .collect();
                assert!(c.printings.iter().any(|p| p.lang == "ja"));
                assert!(c.printings.iter().any(|p| p.lang == "de"));
                let quotes = fetch_prices(ids).await.unwrap();
                assert!(!quotes.quotes.is_empty());
                println!(
                    "{}: {} printings, {} quotes as of {}",
                    c.code,
                    c.printings.len(),
                    quotes.quotes.len(),
                    quotes.date
                );
            });
    }
}
