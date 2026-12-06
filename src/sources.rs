use crate::catalog::{ArtistCredit, CardColor, CardType, Catalog, OracleSection, Printing, Rarity};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const SCRYFALL_CARDS: &str = "https://api.scryfall.com/cards";
const SCRYFALL: &str = "https://api.scryfall.com/cards/search";
const CARDMARKET: &str =
    "https://downloads.s3.cardmarket.com/productCatalog/priceGuide/price_guide_1.json";
const MAX_PAGES: usize = 80;
static SCRYFALL_REQUEST: tokio::sync::Mutex<Option<tokio::time::Instant>> =
    tokio::sync::Mutex::const_new(None);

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

async fn request_scryfall(client: &Client, url: Url) -> Result<reqwest::Response> {
    {
        let mut last_request = SCRYFALL_REQUEST.lock().await;
        if let Some(last) = *last_request {
            tokio::time::sleep_until(last + Duration::from_millis(125)).await;
        }
        *last_request = Some(tokio::time::Instant::now());
    }
    let response = client
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await?;
    ensure!(
        trusted(response.url(), "api.scryfall.com"),
        "unexpected printing source"
    );
    Ok(response)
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
    rarity: Option<String>,
    type_line: Option<String>,
    colors: Option<Vec<String>>,
    watermark: Option<String>,
    oracle_text: Option<String>,
    artist: Option<String>,
    released_at: Option<String>,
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
    name: Option<String>,
    oracle_text: Option<String>,
    artist: Option<String>,
    released_at: Option<String>,
    image_uris: Option<Images>,
    type_line: Option<String>,
    colors: Option<Vec<String>>,
    watermark: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CardMatch {
    pub set_name: String,
    pub printing: Printing,
}

#[derive(Clone, Debug)]
pub struct PrintingPage {
    pub cards: Vec<CardMatch>,
    pub has_more: bool,
}

impl Card {
    fn paper_printing(self) -> Option<CardMatch> {
        if !self.games.iter().any(|g| g == "paper") || self.finishes.is_empty() {
            return None;
        }
        let oracle_text = self.english_oracle();
        let artists = self.artist_credits();
        let release_year = self.release_year();
        let colors = self.card_colors();
        let factions = self.factions();
        let card_types = CardType::from_type_lines(
            self.type_line.as_deref().into_iter().chain(
                self.card_faces
                    .iter()
                    .filter_map(|f| f.type_line.as_deref()),
            ),
        );
        let image = self
            .image_uris
            .or_else(|| self.card_faces.into_iter().find_map(|f| f.image_uris))
            .and_then(|i| i.normal)
            .filter(|s| Url::parse(s).is_ok_and(|u| trusted(&u, "cards.scryfall.io")));
        Some(CardMatch {
            set_name: self.set_name,
            printing: Printing {
                id: self.id,
                set: self.set,
                number: self.collector_number,
                name: self.name,
                printed_name: self.printed_name,
                lang: self.lang,
                finishes: self.finishes,
                image,
                marketplace_id: self.cardmarket_id,
                rarity: self.rarity.as_deref().and_then(Rarity::from_scryfall),
                card_types,
                colors,
                factions,
                oracle_text,
                artists,
                release_year,
            },
        })
    }

    fn artist_credits(&self) -> Vec<ArtistCredit> {
        fn credit(artist: Option<&str>, face: Option<String>) -> Option<ArtistCredit> {
            let name = artist?.trim();
            (!name.is_empty()).then(|| ArtistCredit {
                name: name.to_owned(),
                face,
            })
        }

        let faces: Vec<_> = self
            .card_faces
            .iter()
            .filter_map(|face| credit(face.artist.as_deref(), face.name.clone()))
            .collect();
        // Use explicit face credits when complete. Otherwise a card-wide
        // credit is preferable to guessing which artist painted a face.
        if !faces.is_empty() && faces.len() == self.card_faces.len() {
            faces
        } else if let Some(artist) = credit(self.artist.as_deref(), None) {
            vec![artist]
        } else {
            faces
        }
    }

    fn release_year(&self) -> Option<u16> {
        fn year(date: &str) -> Option<u16> {
            let bytes = date.as_bytes();
            let [y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = bytes else {
                return None;
            };
            if ![y1, y2, y3, y4, m1, m2, d1, d2]
                .into_iter()
                .all(u8::is_ascii_digit)
            {
                return None;
            }
            let year: u16 = date.get(..4)?.parse().ok()?;
            let month: u8 = date.get(5..7)?.parse().ok()?;
            let day: u8 = date.get(8..)?.parse().ok()?;
            (year > 0 && (1..=12).contains(&month) && (1..=31).contains(&day)).then_some(year)
        }

        self.released_at.as_deref().and_then(year).or_else(|| {
            let mut years = self
                .card_faces
                .iter()
                .map(|f| f.released_at.as_deref().and_then(year));
            let first = years.next().flatten()?;
            years.all(|other| other == Some(first)).then_some(first)
        })
    }

    fn english_oracle(&self) -> Option<Vec<OracleSection>> {
        // Canonical Oracle wording is separate from the localized printed text.
        // Prefer complete per-face text so split cards and Adventures keep
        // their labels, falling back to overall text when supplied instead.
        if !self.card_faces.is_empty()
            && self
                .card_faces
                .iter()
                .all(|face| face.oracle_text.is_some())
        {
            return Some(
                self.card_faces
                    .iter()
                    .filter_map(|face| {
                        let text = face.oracle_text.as_ref()?;
                        (!text.trim().is_empty()).then(|| OracleSection {
                            heading: face.name.clone(),
                            text: text.clone(),
                        })
                    })
                    .collect(),
            );
        }
        self.oracle_text.as_ref().map(|text| {
            (!text.trim().is_empty())
                .then(|| OracleSection {
                    heading: None,
                    text: text.clone(),
                })
                .into_iter()
                .collect()
        })
    }

    fn card_colors(&self) -> Option<Vec<CardColor>> {
        // An explicitly empty array means colorless. A missing root value on
        // a multi-faced card falls back to face colors, not color identity.
        let mut colors: Vec<_> = if let Some(colors) = &self.colors {
            colors
                .iter()
                .map(|code| CardColor::from_scryfall(code))
                .collect::<Option<_>>()?
        } else {
            if self.card_faces.is_empty() || self.card_faces.iter().any(|f| f.colors.is_none()) {
                return None;
            }
            self.card_faces
                .iter()
                .filter_map(|f| f.colors.as_ref())
                .flatten()
                .map(|code| CardColor::from_scryfall(code))
                .collect::<Option<_>>()?
        };
        colors.sort_unstable();
        colors.dedup();
        Some(colors)
    }

    fn factions(&self) -> Vec<String> {
        self.watermark
            .as_deref()
            .into_iter()
            .chain(
                self.card_faces
                    .iter()
                    .filter_map(|f| f.watermark.as_deref()),
            )
            .filter_map(watermark_faction)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

// Most watermarks are decorative or relate to a promo. Only recognize actual
// faction emblems. In particular, "planeswalker" and "desparked" are not teams.
fn watermark_faction(mark: &str) -> Option<&'static str> {
    Some(match mark {
        "azorius" => "Azorius",
        "boros" => "Boros",
        "dimir" => "Dimir",
        "golgari" => "Golgari",
        "gruul" => "Gruul",
        "izzet" => "Izzet",
        "orzhov" => "Orzhov",
        "rakdos" => "Rakdos",
        "selesnya" => "Selesnya",
        "simic" => "Simic",
        "abzan" => "Abzan",
        "jeskai" => "Jeskai",
        "mardu" => "Mardu",
        "sultai" => "Sultai",
        "temur" => "Temur",
        "atarka" => "Atarka",
        "dromoka" => "Dromoka",
        "kolaghan" => "Kolaghan",
        "ojutai" => "Ojutai",
        "silumgar" => "Silumgar",
        "brokers" => "Brokers",
        "cabaretti" => "Cabaretti",
        "maestros" => "Maestros",
        "obscura" => "Obscura",
        "riveteers" => "Riveteers",
        "lorehold" => "Lorehold",
        "prismari" => "Prismari",
        "quandrix" => "Quandrix",
        "silverquill" => "Silverquill",
        "witherbloom" => "Witherbloom",
        "mirran" => "Mirran",
        "phyrexian" => "Phyrexian",
        _ => return None,
    })
}

fn printing_search_url(name: &str, page: u32) -> Result<Url> {
    let name = name.replace(['"', '\\'], " ");
    let name = name.trim();
    ensure!(
        (2..=160).contains(&name.chars().count()) && page > 0,
        "invalid card search"
    );
    let mut url = Url::parse(SCRYFALL)?;
    url.query_pairs_mut()
        .append_pair("q", &format!("\"{name}\" game:paper lang:any"))
        .append_pair("unique", "prints")
        .append_pair("include_multilingual", "true")
        .append_pair("include_variations", "true")
        .append_pair("page", &page.to_string());
    Ok(url)
}

pub async fn find_printings(name: &str, page: u32) -> Result<PrintingPage> {
    let url = printing_search_url(name, page)?;
    let response = request_scryfall(&client()?, url).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(PrintingPage {
            cards: vec![],
            has_more: false,
        });
    }
    let result: SearchPage =
        serde_json::from_slice(&read_bounded(response.error_for_status()?, 8_000_000).await?)?;
    let mut ids = HashSet::new();
    let mut cards: Vec<_> = result
        .data
        .into_iter()
        .filter_map(Card::paper_printing)
        .filter(|c| ids.insert(c.printing.id.clone()))
        .collect();
    let query = crate::catalog::normalize(name);
    cards.sort_by_key(|c| {
        let p = &c.printing;
        let exact = [p.display_name(), p.name.as_str()]
            .into_iter()
            .any(|title| crate::catalog::normalize(title) == query);
        (!exact, p.lang != "en")
    });
    Ok(PrintingPage {
        cards,
        has_more: result.has_more,
    })
}

pub async fn find_printing(id: uuid::Uuid) -> Result<CardMatch> {
    let url = Url::parse(&format!("{SCRYFALL_CARDS}/{id}"))?;
    let response = request_scryfall(&client()?, url)
        .await?
        .error_for_status()?;
    let card: Card = serde_json::from_slice(&read_bounded(response, 100_000).await?)?;
    ensure!(card.id == id.to_string(), "unexpected printing ID");
    card.paper_printing().context("not a paper printing")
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
        let response = request_scryfall(&req, url).await?.error_for_status()?;
        let result: SearchPage = serde_json::from_slice(&read_bounded(response, 8_000_000).await?)?;
        for card in result.data.into_iter().filter_map(Card::paper_printing) {
            if card.printing.set != code || !ids.insert(card.printing.id.clone()) {
                continue;
            }
            name.get_or_insert(card.set_name);
            printings.push(card.printing);
        }
        if !result.has_more {
            let name = name.context("no paper printings for this set")?;
            resolve_market_ids(&mut printings);
            fill_missing_oracle_text(&mut printings);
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

fn fill_missing_oracle_text(printings: &mut [Printing]) {
    // When a localization is missing Oracle data, use the matching English
    // printing from this import; never fetch other sets or use printed text.
    let key = |p: &Printing| (p.set.clone(), p.number.clone(), p.name.clone());
    let by_printing: HashMap<_, _> = printings
        .iter()
        .filter(|p| p.lang == "en")
        .filter_map(|p| p.oracle_text.as_ref().map(|text| (key(p), text.clone())))
        .collect();
    for p in printings.iter_mut().filter(|p| p.oracle_text.is_none()) {
        p.oracle_text = by_printing.get(&key(p)).cloned();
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
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "The validated euro price is rounded to whole cents and fits in i64"
                )]
                let cents = (raw * 100.0).round() as i64;
                quotes.push(Quote {
                    id: p.id_product,
                    finish,
                    cents,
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
    fn new_card_search_uses_plain_name_and_lists_physical_localizations() -> Result<()> {
        let query = printing_search_url(" Papierlaterne ", 2)?;
        let pairs: HashMap<_, _> = query.query_pairs().collect();
        assert_eq!(
            pairs.get("q").map(|v| v.as_ref()),
            Some("\"Papierlaterne\" game:paper lang:any")
        );
        assert_eq!(pairs.get("unique").map(|v| v.as_ref()), Some("prints"));
        assert_eq!(
            pairs.get("include_multilingual").map(|v| v.as_ref()),
            Some("true")
        );
        assert_eq!(pairs.get("page").map(|v| v.as_ref()), Some("2"));
        assert!(printing_search_url(" ", 1).is_err());
        assert!(printing_search_url("Papierlaterne", 0).is_err());

        let mut data = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Set Name", "name": "Paper Lantern",
            "printed_name": "Papierlaterne", "collector_number": "1", "lang": "de",
            "games": ["paper"], "finishes": ["foil"]
        });
        let card = serde_json::from_value::<Card>(data.clone())?
            .paper_printing()
            .context("paper card")?;
        assert_eq!(card.printing.display_name(), "Papierlaterne");
        assert_eq!(card.set_name, "Set Name");
        assert_eq!(card.printing.finishes, ["foil"]);
        data["games"] = serde_json::json!(["arena"]);
        assert!(
            serde_json::from_value::<Card>(data)?
                .paper_printing()
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn artist_credits_and_release_year_belong_to_the_printing() -> Result<()> {
        let mut data = serde_json::json!({
            "id": "first", "set": "demo", "set_name": "Test", "name": "First // Second",
            "collector_number": "1", "lang": "en", "games": ["paper"],
            "finishes": ["nonfoil"], "artist": "A. Example & B. Example",
            "released_at": "2001-02-14",
            "card_faces": [
                {"name": "First", "artist": "A. Example"},
                {"name": "Second", "artist": "B. Example"}
            ]
        });
        let parse = |value| -> Result<Printing> {
            Ok(serde_json::from_value::<Card>(value)?
                .paper_printing()
                .context("paper printing")?
                .printing)
        };
        let first = parse(data.clone())?;
        assert_eq!(first.release_year, Some(2001));
        assert_eq!(
            first.artists,
            [
                ArtistCredit {
                    name: "A. Example".into(),
                    face: Some("First".into())
                },
                ArtistCredit {
                    name: "B. Example".into(),
                    face: Some("Second".into())
                },
            ]
        );

        data["id"] = serde_json::json!("reprint");
        data["released_at"] = serde_json::json!("2020-07-04");
        data["artist"] = serde_json::json!("C. Example");
        data.as_object_mut().unwrap().remove("card_faces");
        let reprint = parse(data.clone())?;
        assert_eq!(reprint.release_year, Some(2020));
        assert_eq!(
            reprint.artists,
            [ArtistCredit {
                name: "C. Example".into(),
                face: None
            }]
        );

        data["released_at"] = serde_json::json!("200X-01-03");
        data["artist"] = serde_json::json!(" ");
        let unknown = parse(data.clone())?;
        assert_eq!(unknown.release_year, None);
        assert!(unknown.artists.is_empty());

        data["card_faces"] = serde_json::json!([
            {"name": "First", "artist": "A. Example", "released_at": "2012-01-03"},
            {"name": "Second", "released_at": "2012-01-04"}
        ]);
        let agreed_year = parse(data.clone())?;
        assert_eq!(agreed_year.release_year, Some(2012));
        assert_eq!(agreed_year.artists, [first.artists[0].clone()]);
        data["card_faces"][1]["released_at"] = serde_json::json!("2013-01-04");
        assert_eq!(parse(data)?.release_year, None);
        Ok(())
    }

    #[test]
    fn oracle_uses_english_wording_and_keeps_face_order_and_line_breaks() -> Result<()> {
        let mut data = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Test", "name": "First // Second",
            "collector_number": "1", "lang": "de", "games": ["paper"],
            "finishes": ["nonfoil"], "printed_text": "Lokaler Text",
            "oracle_text": "{T}: This is a sample.\nAnother sample line."
        });
        let card: Card = serde_json::from_value(data.clone())?;
        assert_eq!(
            card.english_oracle(),
            Some(vec![OracleSection {
                heading: None,
                text: "{T}: This is a sample.\nAnother sample line.".into(),
            }])
        );
        data["card_faces"] = serde_json::json!([
            {"name": "First", "oracle_text": "Front face example.", "printed_text": "Vorderseite"},
            {"name": "Second", "oracle_text": "Back face example.", "printed_text": "Rückseite"}
        ]);
        let multi: Card = serde_json::from_value(data.clone())?;
        assert_eq!(
            multi.english_oracle(),
            Some(vec![
                OracleSection {
                    heading: Some("First".into()),
                    text: "Front face example.".into()
                },
                OracleSection {
                    heading: Some("Second".into()),
                    text: "Back face example.".into()
                },
            ])
        );
        data.as_object_mut().unwrap().remove("card_faces");
        data["oracle_text"] = serde_json::json!("");
        let empty: Card = serde_json::from_value(data.clone())?;
        assert_eq!(empty.english_oracle(), Some(vec![]));
        data.as_object_mut().unwrap().remove("oracle_text");
        let unavailable: Card = serde_json::from_value(data)?;
        assert_eq!(unavailable.english_oracle(), None);
        Ok(())
    }

    #[test]
    fn oracle_fallback_uses_only_the_matching_english_printing() {
        let mut printings = crate::catalog::fixture::catalog().printings;
        printings[1].oracle_text = None;
        printings[2].oracle_text = Some(vec![]);
        printings[3].oracle_text = None;
        fill_missing_oracle_text(&mut printings);
        assert!(printings[0].oracle_text.is_some());
        assert_eq!(printings[1].oracle_text, printings[0].oracle_text);
        assert_eq!(printings[2].oracle_text, Some(vec![]));
        assert_eq!(printings[3].oracle_text, None);
        assert_eq!(printings[1].lang, "ja");
    }

    #[test]
    fn card_colors_and_factions_use_only_their_own_source_fields() -> Result<()> {
        let mut data = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Test", "name": "Test",
            "collector_number": "1", "lang": "en", "games": ["paper"],
            "finishes": ["nonfoil"], "rarity": "uncommon", "type_line": "Land",
            "watermark": "planeswalker",
            "colors": [],
            "color_identity": ["G"],
            "card_faces": [
                {"colors": ["G"], "watermark": "selesnya"},
                {"colors": ["W", "G"], "watermark": "desparked"}
            ]
        });
        let printed: Card = serde_json::from_value(data.clone())?;
        assert_eq!(printed.card_colors(), Some(vec![]));
        assert_eq!(printed.factions(), ["Selesnya"]);
        assert_eq!(
            printed.rarity.as_deref().and_then(Rarity::from_scryfall),
            Some(Rarity::Uncommon)
        );
        data.as_object_mut().unwrap().remove("colors");
        let multicolor: Card = serde_json::from_value(data.clone())?;
        assert_eq!(
            multicolor.card_colors(),
            Some(vec![CardColor::White, CardColor::Green])
        );
        data.as_object_mut().unwrap().remove("card_faces");
        let unknown: Card = serde_json::from_value(data)?;
        assert_eq!(unknown.card_colors(), None);
        assert!(unknown.factions().is_empty());
        Ok(())
    }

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
