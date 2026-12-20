use crate::catalog::{
    ArtistCredit, CardClassification, CardColor, CardType, Catalog, ClassifiedFace,
    ClassifiedTypes, GalleryFields, GalleryMetadata, OracleSection, PartKind, PrintTreatment,
    Printing, Rarity, RelatedPart,
};
use crate::pricing::{Download, PriceDownload};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const SCRYFALL_CARDS: &str = "https://api.scryfall.com/cards";
const SCRYFALL: &str = "https://api.scryfall.com/cards/search";
const SCRYFALL_SETS: &str = "https://api.scryfall.com/sets";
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
    send_scryfall(client.get(url)).await
}

async fn send_scryfall(request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    {
        let mut last_request = SCRYFALL_REQUEST.lock().await;
        if let Some(last) = *last_request {
            tokio::time::sleep_until(last + Duration::from_millis(125)).await;
        }
        *last_request = Some(tokio::time::Instant::now());
    }
    let response = request.header("Accept", "application/json").send().await?;
    ensure!(
        trusted(response.url(), "api.scryfall.com"),
        "unexpected printing source"
    );
    Ok(response)
}

const COLLECTION_REQUEST_SIZE: usize = 75;

#[derive(Deserialize)]
struct CollectionResponse {
    data: Vec<Card>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged)]
enum DetailIdentifier<'a> {
    Id {
        id: uuid::Uuid,
    },
    ByNumber {
        set: &'a str,
        collector_number: &'a str,
    },
}

fn cached_detail_identifiers(
    catalog: &Catalog,
    selected: Option<uuid::Uuid>,
) -> Vec<DetailIdentifier<'_>> {
    let ids: Vec<_> = catalog
        .printings
        .iter()
        .filter(|p| !p.is_manual())
        .filter_map(|p| Some((uuid::Uuid::parse_str(&p.id).ok()?, p)))
        .filter(|(id, _)| selected.is_none_or(|selected| *id == selected))
        .collect();
    let english_numbers: HashSet<_> = ids
        .iter()
        .filter(|(_, p)| p.lang == "en")
        .map(|(_, p)| (p.number.as_str(), p.name.as_str()))
        .collect();
    let mut seen = HashSet::new();
    ids.iter()
        .map(|(id, _)| DetailIdentifier::Id { id: *id })
        .chain(ids.iter().filter_map(|(_, p)| {
            (!p.number.is_empty()
                && !english_numbers.contains(&(p.number.as_str(), p.name.as_str())))
            .then_some(DetailIdentifier::ByNumber {
                set: &catalog.code,
                collector_number: &p.number,
            })
        }))
        .filter(|identifier| seen.insert(*identifier))
        .collect()
}

async fn fetch_card_batch(client: &Client, batch: &[DetailIdentifier<'_>]) -> Result<Vec<Card>> {
    let response = send_scryfall(
        client
            .post(format!("{SCRYFALL_CARDS}/collection"))
            .json(&serde_json::json!({ "identifiers": batch })),
    )
    .await?
    .error_for_status()?;
    let result: CollectionResponse =
        serde_json::from_slice(&read_bounded(response, 8_000_000).await?)?;
    Ok(result.data)
}

/// Fill missing catalog fields for exact owned paper printings. Keep partial
/// successes, but stop the background pass on a provider or network failure.
pub async fn fetch_gallery_metadata(
    printing_ids: Vec<uuid::Uuid>,
    set_codes: Vec<String>,
) -> HashMap<String, GalleryMetadata> {
    let mut updates = HashMap::<_, GalleryMetadata>::new();
    let Ok(client) = client() else {
        return updates;
    };
    for ids in printing_ids.chunks(COLLECTION_REQUEST_SIZE) {
        let batch: Vec<_> = ids.iter().map(|&id| DetailIdentifier::Id { id }).collect();
        let Ok(cards) = fetch_card_batch(&client, &batch).await else {
            return updates;
        };
        for card in cards {
            if card.games.iter().any(|g| g == "paper")
                && uuid::Uuid::parse_str(&card.id).is_ok_and(|id| ids.contains(&id))
            {
                let details = GalleryFields {
                    mana_costs: card.mana_costs(),
                    classification: card.classification(),
                    related_parts: Some(card.related_parts()),
                };
                updates
                    .entry(card.set)
                    .or_default()
                    .printings
                    .insert(card.id, details);
            }
        }
    }
    for code in set_codes {
        match fetch_set_year_with(&client, &code).await {
            Ok(Some(year)) => updates.entry(code).or_default().release_year = Some(year),
            Ok(None) => {}
            Err(_) => break,
        }
    }
    updates
}

/// Refresh one printing or the cached portion of a set using exact IDs.
pub async fn fetch_cached_details(
    catalog: Catalog,
    selected: Option<uuid::Uuid>,
) -> Result<Catalog> {
    let identifiers = cached_detail_identifiers(&catalog, selected);
    ensure!(
        !identifiers.is_empty(),
        "no cached paper printings to refresh"
    );
    let client = client()?;
    let mut printings = Vec::new();
    let mut seen = HashSet::new();
    for batch in identifiers.chunks(COLLECTION_REQUEST_SIZE) {
        printings.extend(
            fetch_card_batch(&client, batch)
                .await?
                .into_iter()
                .filter_map(Card::paper_printing)
                .map(|card| card.printing)
                .filter(|p| p.set == catalog.code && seen.insert(p.id.clone())),
        );
    }
    // English fallback rows can fill Oracle text but must never become
    // refresh targets themselves.
    fill_missing_oracle_text(&mut printings);
    let requested: HashSet<_> = identifiers
        .iter()
        .filter_map(|identifier| match identifier {
            DetailIdentifier::Id { id } => Some(id.to_string()),
            DetailIdentifier::ByNumber { .. } => None,
        })
        .collect();
    printings.retain(|p| requested.contains(&p.id));
    if selected.is_some() {
        ensure!(!printings.is_empty(), "selected printing was not found");
    }
    let release_year = match catalog.release_year {
        Some(year) => Some(year),
        None => fetch_set_year_with(&client, &catalog.code)
            .await
            .ok()
            .flatten(),
    };
    Ok(Catalog {
        code: catalog.code,
        name: catalog.name,
        release_year,
        printings,
    })
}

#[derive(Deserialize)]
struct SearchPage<T = Card> {
    data: Vec<T>,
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
    mana_cost: Option<String>,
    oracle_id: Option<String>,
    all_parts: Option<Vec<SourcePart>>,
    cmc: Option<serde_json::Number>,
    keywords: Option<Vec<String>>,
    power: Option<String>,
    toughness: Option<String>,
    color_identity: Option<Vec<String>>,
    layout: Option<String>,
    set_type: Option<String>,
    frame: Option<String>,
    border_color: Option<String>,
    frame_effects: Option<Vec<String>>,
    full_art: Option<bool>,
    promo: Option<bool>,
    promo_types: Option<Vec<String>>,
    reprint: Option<bool>,
    artist: Option<String>,
    released_at: Option<String>,
    image_status: Option<String>,
    image_uris: Option<Images>,
    #[serde(default)]
    card_faces: Vec<Face>,
}

#[derive(Deserialize)]
struct Images {
    large: Option<String>,
    normal: Option<String>,
}

#[derive(Deserialize)]
struct SourcePart {
    id: String,
    component: String,
}

#[derive(Deserialize)]
struct Face {
    name: Option<String>,
    oracle_text: Option<String>,
    mana_cost: Option<String>,
    oracle_id: Option<String>,
    cmc: Option<serde_json::Number>,
    power: Option<String>,
    toughness: Option<String>,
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
        if !is_paper_printing(&self.games, &self.finishes) {
            return None;
        }
        let oracle_text = self.english_oracle();
        let mana_costs = self.mana_costs();
        let classification = self.classification();
        let related_parts = Some(self.related_parts());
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
        let image = if matches!(
            self.image_status.as_deref(),
            Some("missing" | "placeholder")
        ) {
            None
        } else {
            self.image_uris
                .or_else(|| self.card_faces.into_iter().find_map(|f| f.image_uris))
                .and_then(|i| {
                    i.large
                        .into_iter()
                        .chain(i.normal)
                        .find(|s| Url::parse(s).is_ok_and(|u| trusted(&u, "cards.scryfall.io")))
                })
        };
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
                mana_costs,
                classification,
                related_parts,
                artists,
                release_year,
            },
        })
    }

    fn related_parts(&self) -> Vec<RelatedPart> {
        let mut parts: Vec<_> = self
            .all_parts
            .iter()
            .flatten()
            .filter(|part| part.id != self.id)
            .filter_map(|part| {
                let component = match part.component.as_str() {
                    "token" => PartKind::Token,
                    "meld_part" => PartKind::MeldPart,
                    "meld_result" => PartKind::MeldResult,
                    "combo_piece" => PartKind::ComboPiece,
                    _ => return None,
                };
                Some(RelatedPart {
                    id: uuid::Uuid::parse_str(&part.id).ok()?,
                    component,
                })
            })
            .collect();
        parts.sort_unstable();
        parts.dedup();
        parts
    }

    fn classification(&self) -> CardClassification {
        fn oracle_id(id: Option<&str>) -> Option<uuid::Uuid> {
            uuid::Uuid::parse_str(id?).ok()
        }

        fn mana_value(value: Option<&serde_json::Number>) -> Option<serde_json::Number> {
            value
                .filter(|value| value.as_f64().is_some_and(|number| number >= 0.0))
                .cloned()
        }

        fn labels(list: Option<&[String]>) -> Option<Vec<String>> {
            let mut labels: Vec<_> = list?
                .iter()
                .map(|label| label.trim())
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .collect();
            labels.sort_unstable();
            labels.dedup();
            Some(labels)
        }

        fn stat(value: Option<&str>) -> Option<String> {
            value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        }

        let faces = if self.card_faces.is_empty() {
            let line = self.type_line.as_deref().unwrap_or_default();
            let mut faces: Vec<_> = line
                .split("//")
                .map(|line| ClassifiedFace {
                    types: ClassifiedTypes::from_type_line(line),
                    ..ClassifiedFace::default()
                })
                .collect();
            if let [face] = faces.as_mut_slice() {
                face.power = stat(self.power.as_deref());
                face.toughness = stat(self.toughness.as_deref());
            }
            faces.retain(|f| f.types.is_some() || f.power.is_some() || f.toughness.is_some());
            (!faces.is_empty()).then_some(faces)
        } else {
            Some(
                self.card_faces
                    .iter()
                    .map(|face| ClassifiedFace {
                        name: face.name.clone(),
                        oracle_id: oracle_id(face.oracle_id.as_deref()),
                        mana_value: mana_value(face.cmc.as_ref()),
                        types: face
                            .type_line
                            .as_deref()
                            .and_then(ClassifiedTypes::from_type_line),
                        power: stat(face.power.as_deref()),
                        toughness: stat(face.toughness.as_deref()),
                    })
                    .collect(),
            )
        };
        let color_identity = self.color_identity.as_ref().and_then(|codes| {
            let mut colors: Vec<_> = codes
                .iter()
                .map(|code| CardColor::from_scryfall(code))
                .collect::<Option<_>>()?;
            colors.sort_unstable();
            colors.dedup();
            Some(colors)
        });
        CardClassification {
            oracle_id: oracle_id(self.oracle_id.as_deref()),
            mana_value: mana_value(self.cmc.as_ref()),
            color_identity,
            keywords: labels(self.keywords.as_deref()),
            faces,
            treatment: PrintTreatment {
                layout: self.layout.clone(),
                set_type: self.set_type.clone(),
                frame: self.frame.clone(),
                border_color: self.border_color.clone(),
                frame_effects: labels(self.frame_effects.as_deref()),
                full_art: self.full_art,
                promo: self.promo,
                promo_types: labels(self.promo_types.as_deref()),
                reprint: self.reprint,
            },
        }
    }

    fn mana_costs(&self) -> Option<Vec<String>> {
        if !self.card_faces.is_empty()
            && let Some(costs) = self
                .card_faces
                .iter()
                .map(|face| face.mana_cost.as_deref().map(str::trim).map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        {
            return Some(costs);
        }
        self.mana_cost
            .as_deref()
            .filter(|cost| self.card_faces.is_empty() || !cost.trim().is_empty())
            .map(|cost| cost.split("//").map(str::trim).map(str::to_owned).collect())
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
        self.released_at.as_deref().and_then(date_year).or_else(|| {
            let mut years = self
                .card_faces
                .iter()
                .map(|f| f.released_at.as_deref().and_then(date_year));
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
    // Include paper tokens without admitting unrelated extras into name lookup.
    url.query_pairs_mut()
        .append_pair(
            "q",
            &format!("\"{name}\" game:paper lang:any (-is:extra or is:token)"),
        )
        .append_pair("unique", "prints")
        .append_pair("include_extras", "true")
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

/// Localized Scryfall rows can omit the Cardmarket product. Only use the
/// English row for the exact same paper printing, never another number.
pub async fn resolve_marketplace_product(printing: &Printing) -> Result<Option<u64>> {
    if let Some(id) = printing.marketplace_id {
        return Ok(Some(id));
    }
    if printing.lang == "en"
        || printing.is_manual()
        || printing.set.is_empty()
        || printing.number.is_empty()
    {
        return Ok(None);
    }
    let mut url = Url::parse(SCRYFALL_CARDS)?;
    url.path_segments_mut()
        .map_err(|()| anyhow::anyhow!("invalid cards URL"))?
        .extend([printing.set.as_str(), printing.number.as_str(), "en"]);
    let response = request_scryfall(&client()?, url).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let card: Card =
        serde_json::from_slice(&read_bounded(response.error_for_status()?, 100_000).await?)?;
    Ok(matching_marketplace_product(printing, &card))
}

fn matching_marketplace_product(printing: &Printing, english: &Card) -> Option<u64> {
    (english.lang == "en"
        && english.set == printing.set
        && english.collector_number == printing.number
        && english.name == printing.name
        && english.games.iter().any(|g| g == "paper"))
    .then_some(english.cardmarket_id)
    .flatten()
}

pub(crate) fn valid_set_code(code: &str) -> bool {
    (2..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_paper_printing(games: &[String], finishes: &[String]) -> bool {
    !finishes.is_empty() && games.iter().any(|game| game == "paper")
}

fn date_year(date: &str) -> Option<u16> {
    let [y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = date.as_bytes() else {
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

fn parse_set_year(bytes: &[u8], code: &str) -> Option<u16> {
    #[derive(Deserialize)]
    struct SetInfo {
        code: String,
        released_at: Option<String>,
    }
    let info: SetInfo = serde_json::from_slice(bytes).ok()?;
    (info.code == code).then_some(())?;
    date_year(info.released_at.as_deref()?)
}

/// Optional enrichment. A missing set date or failed request must not
/// block card additions or overwrite metadata already cached offline.
pub async fn fetch_set_year(code: &str) -> Option<u16> {
    fetch_set_year_with(&client().ok()?, code)
        .await
        .ok()
        .flatten()
}

async fn fetch_set_year_with(client: &Client, code: &str) -> Result<Option<u16>> {
    if !valid_set_code(code) {
        return Ok(None);
    }
    let req = client
        .get(format!("{SCRYFALL_SETS}/{code}"))
        .timeout(Duration::from_secs(5));
    let response = send_scryfall(req).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let bytes = read_bounded(response.error_for_status()?, 100_000).await?;
    Ok(parse_set_year(&bytes, code))
}

pub async fn fetch_catalog_if_available(code: String) -> Result<Option<Catalog>> {
    let code = code.trim().to_ascii_lowercase();
    if !valid_set_code(&code) {
        return Ok(None);
    }
    let client = client()?;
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
        let response = request_scryfall(&client, url).await?;
        if page == 0 && response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let result: SearchPage<Card> =
            serde_json::from_slice(&read_bounded(response.error_for_status()?, 8_000_000).await?)?;
        for card in result.data.into_iter().filter_map(Card::paper_printing) {
            if card.printing.set == code && ids.insert(card.printing.id.clone()) {
                name.get_or_insert(card.set_name);
                printings.push(card.printing);
            }
        }
        if !result.has_more {
            let Some(name) = name else {
                return Ok(None);
            };
            resolve_market_ids(&mut printings);
            fill_missing_oracle_text(&mut printings);
            return Ok(Some(Catalog {
                release_year: fetch_set_year_with(&client, &code).await.ok().flatten(),
                code,
                name,
                printings,
            }));
        }
        url = Url::parse(&result.next_page.context("incomplete catalog")?)?;
    }
    anyhow::bail!("catalog exceeds page limit")
}

pub async fn fetch_catalog(input: String) -> Result<Catalog> {
    fetch_catalog_if_available(input)
        .await?
        .context("no paper printings for this set")
}

fn printed_identity(p: &Printing) -> (String, String, String) {
    (p.set.clone(), p.number.clone(), p.name.clone())
}

fn resolve_market_ids(printings: &mut [Printing]) {
    // Localized API objects can omit an ID. Use only English candidates
    // for the same set, collector number and canonical name.
    let mut candidates = HashMap::<(String, String, String), HashSet<u64>>::new();
    for p in printings.iter().filter(|p| p.lang == "en") {
        if let Some(id) = p.marketplace_id {
            candidates
                .entry(printed_identity(p))
                .or_default()
                .insert(id);
        }
    }
    for p in printings.iter_mut() {
        if p.marketplace_id.is_none()
            && let Some(ids) = candidates
                .get(&printed_identity(p))
                .filter(|ids| ids.len() == 1)
        {
            p.marketplace_id = ids.iter().next().copied();
        }
    }
}

fn fill_missing_oracle_text(printings: &mut [Printing]) {
    // When a localization is missing Oracle data, use the matching English
    // printing from this import; never fetch other sets or use printed text.
    let by_printing: HashMap<_, _> = printings
        .iter()
        .filter(|p| p.lang == "en")
        .filter_map(|p| {
            p.oracle_text
                .as_ref()
                .map(|text| (printed_identity(p), text.clone()))
        })
        .collect();
    for p in printings.iter_mut().filter(|p| p.oracle_text.is_none()) {
        p.oracle_text = by_printing.get(&printed_identity(p)).cloned();
    }
}

pub const CARD_IMAGE_BYTES: usize = 2_000_000;

pub async fn download_card_image(url: String) -> Result<Vec<u8>> {
    let _parsed = Url::parse(&url)
        .ok()
        .filter(|u| trusted(u, "cards.scryfall.io"))
        .context("invalid image source")?;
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
    read_bounded(response, CARD_IMAGE_BYTES).await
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

#[derive(Debug)]
pub(crate) struct UsdSnapshot {
    pub date: String,
    pub quotes: Vec<UsdQuote>,
}

#[derive(Debug)]
pub(crate) struct UsdQuote {
    pub id: uuid::Uuid,
    pub finish: &'static str,
    pub cents: i64,
}

#[derive(Deserialize)]
struct BulkPriceFile {
    jsonl_download_uri: Option<String>,
    download_uri: Option<String>,
    updated_at: String,
}

impl BulkPriceFile {
    fn download(&self) -> Result<(Url, UsdExportFormat)> {
        let (raw, format) = if let Some(raw) = &self.jsonl_download_uri {
            (raw, UsdExportFormat::JsonLines)
        } else {
            (
                self.download_uri
                    .as_ref()
                    .context("Scryfall price export has no download URL")?,
                UsdExportFormat::Array,
            )
        };
        let url = Url::parse(raw)?;
        ensure!(
            trusted(&url, "data.scryfall.io"),
            "unexpected Scryfall export source"
        );
        Ok((url, format))
    }
}

#[derive(Clone, Copy)]
enum UsdExportFormat {
    JsonLines,
    Array,
}

#[derive(Deserialize)]
struct BulkPriceCard {
    id: uuid::Uuid,
    games: Vec<String>,
    finishes: Vec<String>,
    prices: Option<DollarPrices>,
}

#[derive(Deserialize)]
struct DollarPrices {
    usd: Option<String>,
    usd_foil: Option<String>,
    usd_etched: Option<String>,
}

impl BulkPriceCard {
    fn append_quotes(self, quotes: &mut Vec<UsdQuote>) {
        if !self.games.iter().any(|game| game == "paper") {
            return;
        }
        let Some(prices) = self.prices else { return };
        for (finish, raw) in [
            ("nonfoil", prices.usd),
            ("foil", prices.usd_foil),
            ("etched", prices.usd_etched),
        ] {
            if let Some(cents) = raw.as_deref().and_then(dollar_cents)
                && self.finishes.iter().any(|available| available == finish)
            {
                quotes.push(UsdQuote {
                    id: self.id,
                    finish,
                    cents,
                });
            }
        }
    }
}

fn dollar_cents(value: &str) -> Option<i64> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction = match fraction.as_bytes() {
        [] => 0,
        [tens @ b'0'..=b'9'] => i64::from(tens - b'0') * 10,
        [tens @ b'0'..=b'9', ones @ b'0'..=b'9'] => {
            i64::from(tens - b'0') * 10 + i64::from(ones - b'0')
        }
        _ => return None,
    };
    let cents = whole
        .parse::<i64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(fraction)?;
    (cents > 0).then_some(cents)
}

struct UsdQuotes(Vec<UsdQuote>);

impl<'de> Deserialize<'de> for UsdQuotes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct QuotesVisitor;
        impl<'de> serde::de::Visitor<'de> for QuotesVisitor {
            type Value = UsdQuotes;

            fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                out.write_str("a Scryfall bulk card array")
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<UsdQuotes, A::Error> {
                let mut quotes = Vec::new();
                while let Some(card) = seq.next_element::<BulkPriceCard>()? {
                    card.append_quotes(&mut quotes);
                }
                Ok(UsdQuotes(quotes))
            }
        }
        deserializer.deserialize_seq(QuotesVisitor)
    }
}

const MAX_SCRYFALL_EXPORT: u64 = 1024 * 1024 * 1024;

fn parse_usd_guide(
    input: impl std::io::Read,
    date: String,
    format: UsdExportFormat,
) -> Result<UsdSnapshot> {
    use std::io::{BufRead, BufReader, Read};
    let mut input = BufReader::new(input);
    let input: Box<dyn Read> = if input.fill_buf()?.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::bufread::MultiGzDecoder::new(input))
    } else {
        Box::new(input)
    };
    // Take one extra byte so an export truncated exactly between JSONL rows
    // cannot be mistaken for a complete snapshot.
    let mut limited = BufReader::new(input.take(MAX_SCRYFALL_EXPORT + 1));
    let quotes = match format {
        UsdExportFormat::Array => serde_json::from_reader::<_, UsdQuotes>(&mut limited)?.0,
        UsdExportFormat::JsonLines => {
            let mut quotes = Vec::new();
            for card in
                serde_json::Deserializer::from_reader(&mut limited).into_iter::<BulkPriceCard>()
            {
                card?.append_quotes(&mut quotes);
            }
            quotes
        }
    };
    ensure!(limited.get_ref().limit() > 0, "oversized Scryfall export");
    ensure!(!quotes.is_empty(), "Scryfall export contains no USD quotes");
    Ok(UsdSnapshot { date, quotes })
}

pub(crate) async fn fetch_usd_prices(previous: Option<&str>) -> Result<Download> {
    use std::io::{Seek, SeekFrom};
    use tokio::io::AsyncWriteExt;
    let client = client()?;
    let index = request_scryfall(
        &client,
        Url::parse("https://api.scryfall.com/bulk-data/default-cards")?,
    )
    .await?;
    if let Some(delay) = price_retry_delay(&index) {
        return Ok(Download::RetryLater(delay));
    }
    let meta: BulkPriceFile =
        serde_json::from_slice(&read_bounded(index.error_for_status()?, 128_000).await?)?;
    let (url, format) = meta.download()?;
    let date = source_date(&meta.updated_at)?.to_owned();
    if previous == Some(url.as_str()) {
        return Ok(Download::Unchanged);
    }
    let mut response = client
        .get(url.clone())
        .timeout(Duration::from_secs(300))
        .send()
        .await?;
    ensure!(
        trusted(response.url(), "data.scryfall.io"),
        "unexpected Scryfall export source"
    );
    if let Some(delay) = price_retry_delay(&response) {
        return Ok(Download::RetryLater(delay));
    }
    response = response.error_for_status()?;
    ensure!(
        response
            .content_length()
            .is_none_or(|length| length <= MAX_SCRYFALL_EXPORT),
        "oversized Scryfall export"
    );
    let mut temporary = tokio::fs::File::from_std(tempfile::tempfile()?);
    let mut length = 0;
    while let Some(chunk) = response.chunk().await? {
        length += u64::try_from(chunk.len())?;
        ensure!(length <= MAX_SCRYFALL_EXPORT, "oversized Scryfall export");
        temporary.write_all(&chunk).await?;
    }
    temporary.flush().await?;
    let mut temporary = temporary.into_std().await;
    let snapshot = tokio::task::spawn_blocking(move || {
        temporary.seek(SeekFrom::Start(0))?;
        parse_usd_guide(temporary, date, format)
    })
    .await??;
    Ok(Download::Updated(
        PriceDownload::Scryfall(snapshot),
        Some(url.into()),
    ))
}

fn price_retry_delay(response: &reqwest::Response) -> Option<i64> {
    use reqwest::{StatusCode, header};
    matches!(
        response.status(),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    )
    .then(|| {
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                if let Ok(seconds) = value.parse::<i64>() {
                    return Some(seconds);
                }
                let when = httpdate::parse_http_date(value).ok()?;
                let duration = when
                    .duration_since(std::time::SystemTime::now())
                    .unwrap_or_default();
                Some(i64::try_from(duration.as_secs().saturating_add(1)).unwrap_or(i64::MAX))
            })
            .unwrap_or(900)
            .max(60)
    })
}

pub enum PriceGuideResponse {
    Unchanged,
    Updated(PriceSnapshot, Option<String>),
    RetryLater(i64),
}

pub async fn fetch_prices(etag: Option<&str>) -> Result<PriceGuideResponse> {
    use reqwest::{StatusCode, header};

    let request = client()?
        .get(CARDMARKET)
        .header(header::ACCEPT, "application/json");
    let request = if let Some(etag) = etag {
        request.header(header::IF_NONE_MATCH, etag)
    } else {
        request
    };
    let response = request.send().await?;
    ensure!(
        trusted(response.url(), "downloads.s3.cardmarket.com"),
        "unexpected price guide source"
    );
    if let Some(delay) = price_retry_delay(&response) {
        return Ok(PriceGuideResponse::RetryLater(delay));
    }
    match response.status() {
        StatusCode::NOT_MODIFIED if etag.is_some() => return Ok(PriceGuideResponse::Unchanged),
        StatusCode::OK => {}
        status => anyhow::bail!("unexpected Cardmarket response: {status}"),
    }
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let snapshot = parse_guide(&read_bounded(response, 55_000_000).await?)?;
    Ok(PriceGuideResponse::Updated(snapshot, etag))
}

fn source_date(timestamp: &str) -> Result<&str> {
    timestamp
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
        .context("invalid price guide date")
}

fn parse_guide(bytes: &[u8]) -> Result<PriceSnapshot> {
    let guide: Guide = serde_json::from_slice(bytes)?;
    let date = source_date(&guide.created_at)?.to_owned();
    ensure!(!guide.price_guides.is_empty(), "empty price guide");
    let mut quotes = vec![];
    for p in guide.price_guides {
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
    ensure!(
        !quotes.is_empty(),
        "price guide contains no valid trend quotes"
    );
    Ok(PriceSnapshot { date, quotes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usd_export_keeps_paper_finishes_separate_and_skips_missing_or_invalid_prices() -> Result<()>
    {
        use std::io::Write;
        let data = br#"[
            {"id":"00000000-0000-4000-8000-000000000001","games":["paper"],"finishes":["nonfoil","foil","etched"],"prices":{"usd":"1.23","usd_foil":"2.50","usd_etched":"4.2","eur":"0.99"}},
            {"id":"00000000-0000-4000-8000-000000000002","games":["paper"],"finishes":["foil","etched"],"prices":{"usd":"1.23","usd_foil":null,"usd_etched":"0.001","eur_foil":"0.99"}},
            {"id":"00000000-0000-4000-8000-000000000003","games":["arena"],"finishes":["nonfoil"],"prices":{"usd":"8.00"}}
        ]"#;
        let rows: Vec<serde_json::Value> = serde_json::from_slice(data)?;
        let jsonl = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let mut compressed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        compressed.write_all(jsonl.as_bytes())?;
        let compressed = compressed.finish()?;
        let file: BulkPriceFile = serde_json::from_str(
            r#"{
            "updated_at":"2026-01-03T11:00:00Z",
            "jsonl_download_uri":"https://data.scryfall.io/default-cards/test.jsonl.gz"
        }"#,
        )?;
        let (_, format) = file.download()?;
        for (input, format) in [
            (data.as_slice(), UsdExportFormat::Array),
            (compressed.as_slice(), format),
        ] {
            let result = parse_usd_guide(input, source_date(&file.updated_at)?.into(), format)?;
            assert_eq!(result.date, "2026-01-03");
            let id = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001")?;
            assert_eq!(
                result
                    .quotes
                    .iter()
                    .map(|q| (q.id, q.finish, q.cents))
                    .collect::<Vec<_>>(),
                [(id, "nonfoil", 123), (id, "foil", 250), (id, "etched", 420)]
            );
        }
        assert!(
            parse_usd_guide(
                b"[]".as_slice(),
                "2026-01-03".into(),
                UsdExportFormat::Array
            )
            .is_err()
        );
        for bad in ["0", "NaN", "-1.23", "92233720368547759.00"] {
            assert_eq!(dollar_cents(bad), None);
        }
        Ok(())
    }

    #[test]
    fn catalog_rows_only_keep_paper_printings_with_finishes() -> Result<()> {
        for (games, finishes, expected) in [
            (vec!["paper"], vec!["nonfoil"], true),
            (vec!["paper", "mtgo"], vec!["etched"], true),
            (vec!["arena"], vec!["nonfoil"], false),
            (vec!["paper"], vec![], false),
        ] {
            let card: Card = serde_json::from_value(serde_json::json!({
                "id": "lantern", "set": "demo", "set_name": "Paper Garden", "name": "Paper Lantern",
                "collector_number": "12a", "lang": "en", "games": games, "finishes": finishes
            }))?;
            assert_eq!(card.paper_printing().is_some(), expected);
        }
        Ok(())
    }

    #[test]
    fn partial_refresh_requests_unique_cached_ids_and_only_missing_english_references() -> Result<()>
    {
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "00000000-0000-4000-8000-000000000001", "set": "demo", "number": "1",
                 "name": "Lantern", "lang": "de", "finishes": ["nonfoil"]},
                {"id": "00000000-0000-4000-8000-000000000002", "set": "demo", "number": "1",
                 "name": "Lantern", "lang": "ja", "finishes": ["nonfoil"]},
                {"id": "00000000-0000-4000-8000-000000000003", "set": "demo", "number": "2",
                 "name": "Bell", "lang": "en", "finishes": ["nonfoil"]},
                {"id": "00000000-0000-4000-8000-000000000004", "set": "demo", "number": "2",
                 "name": "Bell", "lang": "de", "finishes": ["nonfoil"]},
                {"id": "manual:3", "set": "demo", "number": "3",
                 "name": "Kite", "lang": "de", "finishes": ["nonfoil"]}
            ]
        }))?;
        let ids = cached_detail_identifiers(&catalog, None);
        assert_eq!(ids.chunks(COLLECTION_REQUEST_SIZE).count(), 1);
        assert_eq!(
            serde_json::to_value(ids)?,
            serde_json::json!([
                {"id":"00000000-0000-4000-8000-000000000001"},
                {"id":"00000000-0000-4000-8000-000000000002"},
                {"id":"00000000-0000-4000-8000-000000000003"},
                {"id":"00000000-0000-4000-8000-000000000004"},
                {"set":"demo", "collector_number":"1"}
            ])
        );
        Ok(())
    }

    #[test]
    fn one_printing_refresh_requests_its_id_and_english_reference_only() -> Result<()> {
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "00000000-0000-4000-8000-000000000001", "set": "demo", "number": "1",
                 "name": "Lantern", "lang": "de", "finishes": ["nonfoil"]},
                {"id": "00000000-0000-4000-8000-000000000002", "set": "demo", "number": "1",
                 "name": "Lantern", "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let id = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001")?;
        assert_eq!(
            serde_json::to_value(cached_detail_identifiers(&catalog, Some(id)))?,
            serde_json::json!([{"id":id}, {"set":"demo", "collector_number":"1"}]),
        );
        assert!(cached_detail_identifiers(&catalog, Some(uuid::Uuid::nil())).is_empty());
        Ok(())
    }

    #[test]
    fn full_set_pricing_does_not_infer_a_product_from_another_localization() -> Result<()> {
        let mut rows: Vec<Printing> = serde_json::from_value(serde_json::json!([
            {"id":"de", "set":"demo", "name":"Lantern", "number":"1", "lang":"de",
             "finishes":["nonfoil"]},
            {"id":"ja", "set":"demo", "name":"Lantern", "number":"1", "lang":"ja",
             "finishes":["nonfoil"], "marketplace_id":17},
            {"id":"different-name", "set":"demo", "name":"Other", "number":"1", "lang":"en",
             "finishes":["nonfoil"], "marketplace_id":18},
            {"id":"en", "set":"demo", "name":"Lantern", "number":"1", "lang":"en",
             "finishes":["nonfoil"], "marketplace_id":19}
        ]))?;
        let english = rows.pop().context("English fixture")?;
        resolve_market_ids(&mut rows);
        assert_eq!(rows[0].marketplace_id, None);
        rows.push(english);
        resolve_market_ids(&mut rows);
        assert_eq!(rows[0].marketplace_id, Some(19));
        assert_eq!(rows[1].marketplace_id, Some(17));
        Ok(())
    }

    #[test]
    fn collection_response_has_no_pagination_fields() -> Result<()> {
        let response: CollectionResponse = serde_json::from_value(serde_json::json!({
            "object": "list", "not_found": [], "data": [{
                "id": "de-12", "set": "demo", "set_name": "Paper Garden", "collector_number": "12",
                "name": "Paper Lantern", "lang": "de", "games": ["paper"],
                "finishes": ["nonfoil", "foil"]
            }]
        }))?;
        assert_eq!(
            response.data.first().map(|card| card.lang.as_str()),
            Some("de")
        );
        Ok(())
    }

    #[test]
    fn localized_price_uses_only_the_matching_english_paper_printing() -> Result<()> {
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": "de-12", "set": "demo", "number": "12", "name": "Paper Lantern",
            "lang": "de", "finishes": ["nonfoil", "foil"]
        }))?;
        let mut english: Card = serde_json::from_value(serde_json::json!({
            "id": "en-12", "set": "demo", "set_name": "Paper Garden", "collector_number": "12",
            "name": "Paper Lantern", "lang": "en", "games": ["paper"],
            "finishes": ["nonfoil", "foil"], "cardmarket_id": 42
        }))?;
        assert_eq!(matching_marketplace_product(&printing, &english), Some(42));
        english.collector_number = "12a".into();
        assert_eq!(matching_marketplace_product(&printing, &english), None);
        Ok(())
    }

    #[test]
    fn paper_printings_save_explicit_scryfall_links_and_known_empty_results() -> Result<()> {
        let id = uuid::Uuid::from_u128(1);
        let token = uuid::Uuid::from_u128(2);
        let meld = uuid::Uuid::from_u128(3);
        let mut card = serde_json::json!({
            "id": id, "set": "demo", "set_name": "Paper Garden", "name": "Paper Lantern",
            "collector_number": "1", "lang": "en", "games": ["paper"], "finishes": ["nonfoil"],
            "all_parts": [
                {"id": id, "component": "combo_piece"},
                {"id": token, "component": "token"},
                {"id": token, "component": "token"},
                {"id": meld, "component": "meld_result"},
                {"id": "bad-id", "component": "token"},
                {"id": meld, "component": "future-role"}
            ],
        });
        let parse = |value| -> Result<_> {
            Ok(serde_json::from_value::<Card>(value)?
                .paper_printing()
                .context("paper printing")?
                .printing
                .related_parts)
        };
        assert_eq!(
            parse(card.clone())?,
            Some(vec![
                RelatedPart {
                    id: token,
                    component: PartKind::Token
                },
                RelatedPart {
                    id: meld,
                    component: PartKind::MeldResult
                },
            ])
        );
        card.as_object_mut()
            .context("card fixture")?
            .remove("all_parts");
        assert_eq!(parse(card)?, Some(vec![]));
        Ok(())
    }

    #[test]
    fn paper_tokens_are_discoverable_and_keep_their_source_rarity_and_type() -> Result<()> {
        let url = printing_search_url("Paper Coin", 1)?;
        let pairs: HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(
            pairs.get("include_extras").map(|v| v.as_ref()),
            Some("true")
        );
        assert!(
            pairs
                .get("q")
                .is_some_and(|q| q.contains("(-is:extra or is:token)"))
        );
        let mut card = serde_json::json!({
            "id": "coin", "set": "demo", "set_name": "Set Name", "name": "Paper Coin",
            "collector_number": "1", "lang": "en", "games": ["paper"],
            "finishes": ["nonfoil"], "rarity": "common", "type_line": "Token Artifact — Coin",
            "layout": "token"
        });
        for (layout, token) in [
            ("token", true),
            ("double_faced_token", true),
            ("emblem", false),
        ] {
            card["layout"] = serde_json::json!(layout);
            let p = serde_json::from_value::<Card>(card.clone())?
                .paper_printing()
                .context("paper card")?
                .printing;
            assert_eq!(p.token_status(), Some(token));
            assert_eq!(p.rarity, Some(Rarity::Common));
            assert_eq!(p.card_types, [CardType::Artifact]);
        }
        Ok(())
    }

    #[test]
    fn new_card_search_uses_plain_name_and_lists_physical_localizations() -> Result<()> {
        let query = printing_search_url(" Papierlaterne ", 2)?;
        let pairs: HashMap<_, _> = query.query_pairs().collect();
        assert!(
            pairs
                .get("q")
                .is_some_and(|q| q.starts_with("\"Papierlaterne\" game:paper lang:any"))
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
    fn set_year_uses_only_the_matching_sets_release_date() {
        let data = br#"{"code":"demo","released_at":"1996-07-12"}"#;
        assert_eq!(parse_set_year(data, "demo"), Some(1996));
        assert_eq!(parse_set_year(data, "other"), None);
        assert_eq!(
            parse_set_year(br#"{"code":"demo","released_at":null}"#, "demo"),
            None
        );
        assert_eq!(
            parse_set_year(br#"{"code":"demo","released_at":"1996-50-12"}"#, "demo"),
            None
        );
    }

    #[test]
    fn classification_preserves_faces_fractional_values_and_printing_traits() -> Result<()> {
        let data = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Set Name", "name": "First // Second",
            "collector_number": "1", "lang": "de", "games": ["paper"],
            "finishes": ["nonfoil"], "colors": ["U"],
            "cmc": 2.5, "color_identity": ["W", "U"], "keywords": ["Flying"],
            "oracle_id": "862fedf4-c08c-4bd0-9747-ef137d160f66",
            "layout": "modal_dfc", "set_type": "expansion", "frame": "2015",
            "border_color": "borderless", "frame_effects": ["showcase"],
            "full_art": false, "promo": true, "promo_types": ["release"], "reprint": true,
            "card_faces": [
                {"name": "First", "type_line": "Legendary Creature — Time Lord Pilot"},
                {"name": "Second", "type_line": "Artifact — Vehicle"}
            ],
        });
        let parse = |value| -> Result<Printing> {
            Ok(serde_json::from_value::<Card>(value)?
                .paper_printing()
                .context("paper card")?
                .printing)
        };
        let p = parse(data.clone())?;
        assert_eq!(p.colors.as_deref(), Some(&[CardColor::Blue][..]));
        assert_eq!(
            serde_json::to_value(&p.classification)?,
            serde_json::json!({
                "oracle_id": "862fedf4-c08c-4bd0-9747-ef137d160f66",
                "mana_value": 2.5, "color_identity": ["white", "blue"], "keywords": ["Flying"],
                "faces": [
                    {"name": "First", "types": {
                        "type_line": "Legendary Creature — Time Lord Pilot",
                        "supertypes": ["Legendary"], "subtypes": ["Time Lord", "Pilot"]
                    }},
                    {"name": "Second", "types": {
                        "type_line": "Artifact — Vehicle",
                        "supertypes": [], "subtypes": ["Vehicle"]
                    }},
                ],
                "treatment": {
                    "layout": "modal_dfc", "set_type": "expansion", "frame": "2015",
                    "border_color": "borderless", "frame_effects": ["showcase"],
                    "full_art": false, "promo": true, "promo_types": ["release"], "reprint": true,
                },
            })
        );

        let mut reversible = data;
        reversible["oracle_id"] = serde_json::Value::Null;
        reversible["cmc"] = serde_json::Value::Null;
        reversible["card_faces"][0]["oracle_id"] =
            serde_json::json!("57a7b027-20bb-4854-b3f0-8fd39e68efe5");
        reversible["card_faces"][0]["cmc"] = serde_json::json!(0);
        reversible["color_identity"] = serde_json::json!([]);
        reversible["keywords"] = serde_json::Value::Null;
        let p = parse(reversible)?;
        assert!(p.classification.oracle_id.is_none());
        assert!(p.classification.mana_value.is_none());
        assert!(p.classification.keywords.is_none());
        assert_eq!(p.classification.color_identity, Some(vec![]));
        let face = p
            .classification
            .faces
            .as_deref()
            .and_then(|faces| faces.first())
            .context("classified first face")?;
        assert_eq!(
            face.mana_value
                .as_ref()
                .and_then(serde_json::Number::as_u64),
            Some(0)
        );
        assert!(face.oracle_id.is_some());
        Ok(())
    }

    #[test]
    fn combat_stats_keep_the_printed_value_and_face() -> Result<()> {
        let mut data = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Set Name", "name": "Paper Scout",
            "collector_number": "1", "lang": "en", "games": ["paper"],
            "finishes": ["nonfoil"], "type_line": "Creature — Scout",
            "power": "0", "toughness": "1+*"
        });
        let stats = |data: &serde_json::Value| -> Result<Vec<_>> {
            let card = serde_json::from_value::<Card>(data.clone())?;
            Ok(card
                .classification()
                .faces
                .context("classified faces")?
                .into_iter()
                .map(|face| (face.power, face.toughness))
                .collect())
        };
        assert_eq!(stats(&data)?, [(Some("0".into()), Some("1+*".into()))]);

        data["card_faces"] = serde_json::json!([
            {"type_line": "Creature — Scout", "power": "2", "toughness": "3"},
            {"type_line": "Artifact", "power": null}
        ]);
        assert_eq!(
            stats(&data)?,
            [(Some("2".into()), Some("3".into())), (None, None)]
        );
        Ok(())
    }

    #[test]
    fn mana_cost_uses_symbols_in_face_order_and_distinguishes_empty_from_zero() -> Result<()> {
        let card = serde_json::json!({
            "id": "test", "set": "demo", "set_name": "Set Name", "name": "Paper Lantern",
            "collector_number": "1", "lang": "de", "games": ["paper"],
            "finishes": ["nonfoil"], "colors": ["G"], "cmc": 5
        });
        for (fields, expected) in [
            (serde_json::json!({}), None),
            (serde_json::json!({"mana_cost": ""}), Some(vec![""])),
            (serde_json::json!({"mana_cost": "{0}"}), Some(vec!["{0}"])),
            (
                serde_json::json!({"mana_cost": "{X}{C}{2/U} // {W/P}"}),
                Some(vec!["{X}{C}{2/U}", "{W/P}"]),
            ),
            (
                serde_json::json!({
                    "mana_cost": "",
                    "card_faces": [{"mana_cost": "{3}{U}"}, {"mana_cost": ""}]
                }),
                Some(vec!["{3}{U}", ""]),
            ),
            (
                serde_json::json!({
                    "mana_cost": "",
                    "card_faces": [{"mana_cost": "{3}{U}"}, {}]
                }),
                None,
            ),
        ] {
            let mut input = card.clone();
            input
                .as_object_mut()
                .context("test card")?
                .extend(fields.as_object().context("test costs")?.clone());
            let p = serde_json::from_value::<Card>(input)?
                .paper_printing()
                .context("paper card")?
                .printing;
            assert_eq!(
                p.mana_costs,
                expected.map(|v| v.into_iter().map(str::to_owned).collect())
            );
        }
        Ok(())
    }

    #[test]
    fn card_images_prefer_large_scans_with_a_trusted_normal_fallback() -> Result<()> {
        let large = "https://cards.scryfall.io/large/front/demo.jpg";
        let normal = "https://cards.scryfall.io/normal/front/demo.jpg";
        for (candidate, expected) in [(large, large), ("https://example.org/other.jpg", normal)] {
            let card = serde_json::from_value::<Card>(serde_json::json!({
                "id":"a", "set":"demo", "set_name":"Garden", "name":"Lantern",
                "collector_number":"1", "lang":"en", "games":["paper"], "finishes":["foil"],
                "image_uris":{"normal":normal, "large":candidate}
            }))?;
            assert_eq!(
                card.paper_printing()
                    .context("paper")?
                    .printing
                    .image
                    .as_deref(),
                Some(expected)
            );
        }
        Ok(())
    }

    #[test]
    fn printing_images_do_not_use_scryfall_placeholders() -> Result<()> {
        let url =
            "https://cards.scryfall.io/normal/front/0/0/00000000-0000-0000-0000-000000000001.jpg";
        for (status, expected) in [
            ("highres_scan", Some(url)),
            ("lowres", Some(url)),
            ("placeholder", None),
            ("missing", None),
        ] {
            let card = serde_json::from_value::<Card>(serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000001",
                "set": "demo", "set_name": "Paper Garden", "name": "Paper Lantern",
                "collector_number": "1", "lang": "de", "games": ["paper"],
                "finishes": ["nonfoil"], "image_status": status, "image_uris": {"normal": url},
            }))?;
            let matched = card.paper_printing().context("paper card")?;
            assert_eq!(matched.printing.image.as_deref(), expected, "{status}");
        }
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
        let s = parse_guide(data).unwrap();
        assert_eq!(s.date, "2026-01-02");
        assert_eq!(
            s.quotes
                .iter()
                .map(|q| (q.id, q.finish, q.cents))
                .collect::<Vec<_>>(),
            vec![
                (19, "nonfoil", 119),
                (19, "foil", 405),
                (23, "nonfoil", 9000),
                (23, "foil", 1000)
            ]
        );
    }

    #[test]
    #[ignore = "downloads the live Scryfall bulk export"]
    fn public_scryfall_usd_smoke() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let Download::Updated(PriceDownload::Scryfall(snapshot), Some(version)) =
                    fetch_usd_prices(None).await?
                else {
                    anyhow::bail!("expected a Scryfall price snapshot");
                };
                assert!(
                    snapshot
                        .quotes
                        .iter()
                        .any(|quote| quote.finish == "nonfoil")
                );
                assert!(snapshot.quotes.iter().any(|quote| quote.finish == "foil"));
                assert!(snapshot.quotes.iter().any(|quote| quote.finish == "etched"));
                assert!(matches!(
                    fetch_usd_prices(Some(&version)).await?,
                    Download::Unchanged
                ));
                println!(
                    "{} USD quotes as of {}",
                    snapshot.quotes.len(),
                    snapshot.date
                );
                Ok(())
            })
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
                let ids: HashSet<_> = c
                    .printings
                    .iter()
                    .filter_map(|p| p.marketplace_id)
                    .collect();
                assert!(c.printings.iter().any(|p| p.lang == "ja"));
                assert!(c.printings.iter().any(|p| p.lang == "de"));
                let PriceGuideResponse::Updated(quotes, _) = fetch_prices(None).await.unwrap()
                else {
                    panic!("expected a downloadable guide");
                };
                assert!(quotes.quotes.iter().any(|q| ids.contains(&q.id)));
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
