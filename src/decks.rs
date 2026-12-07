use crate::{
    catalog::{Catalog, CollectionSummary, Entry, Printing, language_key, normalize},
    store::{MAX_BATCH, SavedPrices, ValueEstimate},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS decks(
        id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, name_key TEXT NOT NULL UNIQUE);
    CREATE TABLE IF NOT EXISTS deck_members(
        deck_id TEXT NOT NULL, printing_id TEXT NOT NULL, language TEXT NOT NULL,
        finish TEXT NOT NULL, PRIMARY KEY(deck_id,printing_id,language,finish),
        FOREIGN KEY(deck_id) REFERENCES decks(id) ON DELETE CASCADE,
        FOREIGN KEY(printing_id,language,finish)
            REFERENCES inventory(printing_id,language,finish) ON DELETE CASCADE);
    CREATE INDEX IF NOT EXISTS deck_members_copy ON deck_members(printing_id,language,finish);";

#[derive(Clone, Debug, Serialize)]
pub struct Deck {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct DeckContents {
    pub deck: Deck,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeckPosition {
    pub printing_id: String,
    /// The actual inventory language, not necessarily the printing language.
    pub language: String,
    pub finish: String,
}

impl From<&Entry> for DeckPosition {
    fn from(entry: &Entry) -> Self {
        Self {
            printing_id: entry.printing_id.clone(),
            language: entry.language.clone(),
            finish: entry.finish.clone(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeckEdit {
    Rename { name: String },
    Delete,
    Attach { positions: Vec<DeckPosition> },
    Detach { positions: Vec<DeckPosition> },
}

#[derive(Serialize)]
pub struct DeckSet<'a> {
    pub code: Option<&'a str>,
    pub name: Option<&'a str>,
}

#[derive(Serialize)]
pub struct DeckSummary<'a> {
    #[serde(flatten)]
    pub deck: &'a Deck,
    pub sets: Vec<DeckSet<'a>>,
    pub counts: CollectionSummary,
    pub estimate: Option<ValueEstimate<'a>>,
}

pub fn summaries<'a>(
    decks: &'a [DeckContents],
    catalogs: impl IntoIterator<Item = &'a Catalog>,
    prices: &'a SavedPrices,
) -> impl Iterator<Item = DeckSummary<'a>> + 'a {
    let printings: HashMap<_, _> = catalogs
        .into_iter()
        .flat_map(|catalog| {
            catalog
                .printings
                .iter()
                .map(move |p| (p.id.as_str(), (p, catalog)))
        })
        .collect();
    decks.iter().map(move |deck| {
        let printings: HashMap<&str, (&Printing, &Catalog)> = deck
            .entries
            .iter()
            .filter_map(|entry| printings.get_key_value(entry.printing_id.as_str()))
            .map(|(&id, &data)| (id, data))
            .collect();
        let sets: BTreeMap<_, _> = printings
            .values()
            .map(|(_, catalog)| (catalog.code.as_str(), catalog.name.as_str()))
            .collect();
        let total = prices.total(&deck.entries, |id| printings.get(id).map(|(p, _)| *p));
        DeckSummary {
            deck: &deck.deck,
            estimate: prices.estimate(total),
            sets: sets
                .into_iter()
                .map(|(code, name)| DeckSet {
                    code: (!code.is_empty()).then_some(code),
                    name: (!name.is_empty()).then_some(name),
                })
                .collect(),
            counts: CollectionSummary::from_printings(
                printings.values().map(|(p, _)| *p),
                &deck.entries,
            ),
        }
    })
}

/// MCP can resolve or create a named deck. A desktop picker targets a stable ID.
#[derive(Clone, Copy)]
pub enum DeckTarget<'a> {
    Name(&'a str),
    Existing(Uuid),
}

impl DeckTarget<'_> {
    pub(crate) fn receipt_key(self) -> Result<(&'static str, String)> {
        Ok(match self {
            Self::Name(name) => ("name", DeckName::parse(name)?.key),
            Self::Existing(id) => ("id", id.to_string()),
        })
    }

    pub(crate) fn resolve(self, db: &Connection) -> Result<Uuid> {
        match self {
            Self::Name(name) => Ok(DeckName::parse(name)?.get_or_create(db)?.id),
            Self::Existing(id) => {
                require_deck(db, &id.to_string())?;
                Ok(id)
            }
        }
    }
}

pub(crate) struct DeckName<'a> {
    name: &'a str,
    pub key: String,
}

impl<'a> DeckName<'a> {
    pub fn parse(name: &'a str) -> Result<Self> {
        let name = name.trim();
        ensure!(
            (1..=160).contains(&name.chars().count()) && !name.chars().any(char::is_control),
            "invalid deck name"
        );
        Ok(Self {
            name,
            key: normalize(name),
        })
    }

    pub fn get_or_create(&self, db: &Connection) -> Result<Deck> {
        let id = Uuid::new_v4().to_string();
        db.execute(
            "INSERT INTO decks(id,name,name_key) VALUES(?,?,?) ON CONFLICT(name_key) DO NOTHING",
            params![id, self.name, self.key],
        )?;
        let (id, name): (String, String) = db.query_row(
            "SELECT id,name FROM decks WHERE name_key=?",
            [&self.key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Deck {
            id: id.parse()?,
            name,
        })
    }
}

pub(crate) fn contents(db: &Connection, key: Option<&str>) -> Result<Vec<DeckContents>> {
    let mut statement = db.prepare(
        "SELECT d.id,d.name,i.printing_id,i.language,i.finish,i.quantity
         FROM decks d LEFT JOIN (
            deck_members m INNER JOIN inventory i USING(printing_id,language,finish)
         ) ON m.deck_id=d.id
         WHERE (?1 IS NULL OR d.name_key=?1)
         ORDER BY d.name_key,i.printing_id,i.language,i.finish",
    )?;
    let mut rows = statement.query([key])?;
    let mut decks: Vec<DeckContents> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let id = id.parse()?;
        if decks.last().is_none_or(|d| d.deck.id != id) {
            decks.push(DeckContents {
                deck: Deck {
                    id,
                    name: row.get(1)?,
                },
                entries: Vec::new(),
            });
        }
        if let Some(deck) = decks.last_mut()
            && let Some(printing_id) = row.get::<_, Option<String>>(2)?
        {
            deck.entries.push(Entry {
                printing_id,
                language: row.get(3)?,
                finish: row.get(4)?,
                quantity: row.get(5)?,
            });
        }
    }
    Ok(decks)
}

pub(crate) fn attach(
    db: &Connection,
    id: Uuid,
    printing: &str,
    language: &str,
    finish: &str,
) -> Result<()> {
    db.execute(
        "INSERT INTO deck_members(deck_id,printing_id,language,finish) VALUES(?,?,?,?)
         ON CONFLICT(deck_id,printing_id,language,finish) DO NOTHING",
        params![id.to_string(), printing, language, finish],
    )?;
    Ok(())
}

fn require_deck(db: &Connection, id: &str) -> Result<()> {
    ensure!(
        db.query_row("SELECT 1 FROM decks WHERE id=?", [id], |_| Ok(()))
            .optional()?
            .is_some(),
        "unknown deck"
    );
    Ok(())
}

pub(crate) fn edit(db: &Connection, id: Uuid, edit: &DeckEdit) -> Result<()> {
    let id_key = id.to_string();
    require_deck(db, &id_key)?;
    match edit {
        DeckEdit::Rename { name } => {
            let name = DeckName::parse(name)?;
            ensure!(
                db.query_row(
                    "SELECT 1 FROM decks WHERE name_key=? AND id<>?",
                    params![name.key, id_key],
                    |_| Ok(()),
                )
                .optional()?
                .is_none(),
                "deck name already in use"
            );
            db.execute(
                "UPDATE decks SET name=?,name_key=? WHERE id=?",
                params![name.name, name.key, id_key],
            )?;
        }
        DeckEdit::Delete => {
            db.execute("DELETE FROM decks WHERE id=?", [&id_key])?;
        }
        DeckEdit::Attach { positions } | DeckEdit::Detach { positions } => {
            ensure!(
                (1..=MAX_BATCH).contains(&positions.len()),
                "invalid positions"
            );
            for pos in positions {
                let lang = language_key(&pos.language).context("invalid language")?;
                if matches!(edit, DeckEdit::Attach { .. }) {
                    ensure!(
                        db.query_row(
                            "SELECT 1 FROM inventory WHERE printing_id=? AND language=? AND finish=?",
                            params![pos.printing_id, lang, pos.finish],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some(),
                        "deck position is not in the collection"
                    );
                    attach(db, id, &pos.printing_id, &lang, &pos.finish)?;
                } else {
                    db.execute(
                        "DELETE FROM deck_members
                         WHERE deck_id=? AND printing_id=? AND language=? AND finish=?",
                        params![id_key, pos.printing_id, lang, pos.finish],
                    )?;
                }
            }
        }
    }
    Ok(())
}
