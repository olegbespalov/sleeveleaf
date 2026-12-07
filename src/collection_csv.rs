use crate::{
    catalog::{ManualCard, ManualFinish},
    store::{ManualAddition, Store},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    fs::File,
    io::{Read, Write},
    path::Path,
};
use uuid::Uuid;

const REQUIRED: [&str; 4] = ["name", "language", "finish", "quantity"];
const HEADER: [&str; 8] = [
    "name",
    "set",
    "set_name",
    "collector_number",
    "language",
    "finish",
    "quantity",
    "scryfall_id",
];
const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CsvCounts {
    pub positions: usize,
    pub copies: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsvError {
    Header,
    Row(u64),
    TooLarge,
    Read,
}

impl fmt::Display for CsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Header => f.write_str("Invalid collection CSV header"),
            Self::Row(line) => write!(f, "Invalid collection CSV at line {line}"),
            Self::TooLarge => f.write_str("Collection CSV exceeds 32 MiB"),
            Self::Read => f.write_str("Could not read the CSV file"),
        }
    }
}

impl std::error::Error for CsvError {}

#[derive(Deserialize)]
struct Record {
    name: String,
    set: Option<String>,
    set_name: Option<String>,
    collector_number: Option<String>,
    language: String,
    finish: ManualFinish,
    quantity: u32,
    scryfall_id: Option<Uuid>,
}

#[derive(Debug)]
pub(crate) struct CsvRow {
    pub line: u64,
    pub id: Option<Uuid>,
    pub addition: ManualAddition,
}

#[derive(Debug)]
pub struct CollectionCsv {
    rows: Vec<CsvRow>,
    digest: [u8; 32],
    counts: CsvCounts,
}

impl CollectionCsv {
    pub fn from_file(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)
            .context(CsvError::Read)?
            .take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .context(CsvError::Read)?;
        Self::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= MAX_FILE_BYTES, CsvError::TooLarge);
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(bytes);
        let headers = reader.headers().context(CsvError::Header)?.clone();
        let unique: HashSet<_> = headers.iter().collect();
        ensure!(
            unique.len() == headers.len()
                && REQUIRED.iter().all(|column| unique.contains(column))
                && unique.iter().all(|column| HEADER.contains(column)),
            CsvError::Header
        );
        let mut import = Self {
            rows: Vec::new(),
            digest: Sha256::digest(bytes).into(),
            counts: CsvCounts::default(),
        };
        for result in reader.records() {
            let record = result.map_err(|error| {
                let line = error.position().map_or(2, csv::Position::line);
                anyhow::Error::new(error).context(CsvError::Row(line))
            })?;
            let line = record.position().map_or(2, csv::Position::line);
            let row: Record = record
                .deserialize(Some(&headers))
                .context(CsvError::Row(line))?;
            let addition = Store::prepare_manual_card(&ManualCard {
                name: row.name,
                set: row.set,
                set_name: row.set_name,
                collector_number: row.collector_number,
                language: row.language,
                finish: row.finish,
                quantity: row.quantity,
            })
            .context(CsvError::Row(line))?;
            ensure!(
                row.scryfall_id.is_none() || addition.has_set(),
                CsvError::Row(line)
            );
            import.counts.copies += u64::from(addition.quantity());
            import.rows.push(CsvRow {
                line,
                id: row.scryfall_id,
                addition,
            });
        }
        import.counts.positions = import.rows.len();
        Ok(import)
    }

    pub fn counts(&self) -> CsvCounts {
        self.counts
    }

    pub(crate) fn rows(&self) -> &[CsvRow] {
        &self.rows
    }

    pub(crate) fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

pub fn export_file(store: &mut Store, path: &Path) -> Result<CsvCounts> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    let counts = export(store, temporary.as_file_mut())?;
    temporary.persist(path)?;
    Ok(counts)
}

fn export(store: &mut Store, output: impl Write) -> Result<CsvCounts> {
    let (sets, copies) = store.collection_snapshot()?;
    let printings: HashMap<_, _> = sets
        .iter()
        .flat_map(|saved| {
            saved.catalog.printings.iter().map(|printing| {
                (
                    printing.id.as_str(),
                    (printing, saved.catalog.name.as_str()),
                )
            })
        })
        .collect();
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(output);
    writer.write_record(HEADER)?;
    let mut counts = CsvCounts::default();
    for copy in &copies {
        let (printing, set_name) = printings
            .get(copy.printing_id.as_str())
            .context("Owned printing is missing from the catalog")?;
        writer.write_record([
            printing.name.as_str(),
            printing.set.as_str(),
            set_name,
            printing.collector_number().unwrap_or_default(),
            copy.language.as_str(),
            copy.finish.as_str(),
            &copy.quantity.to_string(),
            if printing.is_manual() {
                ""
            } else {
                printing.id.as_str()
            },
        ])?;
        counts.positions += 1;
        counts.copies += u64::from(copy.quantity);
    }
    writer.flush()?;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, Entry, fixture},
        store::Receipt,
    };

    #[test]
    fn export_and_import_keep_owned_languages_finishes_and_unknown_fields() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut source = Store::open(&temp.path().join("from.sqlite3"))?;
        let mut catalog = fixture::catalog();
        let printing = catalog.printings.get_mut(1).context("localized fixture")?;
        printing.id = Uuid::new_v4().to_string();
        let official = Entry {
            printing_id: printing.id.clone(),
            language: "custom language".into(),
            finish: "foil".into(),
            quantity: 3,
        };
        source.cache_full_set(catalog.clone())?;
        source.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![official.clone()],
            },
        )?;
        let manual = CollectionCsv::parse(
            "\u{feff}finish,name,quantity,language\r\netched,\"Лес, \"\"Туман\"\"\",2,ru\r\n"
                .as_bytes(),
        )?;
        source.import_collection_csv(Uuid::new_v4(), &manual)?;
        source.create_deck("Do not export decks")?;

        let path = temp.path().join("copies.csv");
        let counts = export_file(&mut source, &path)?;
        assert_eq!(
            counts,
            CsvCounts {
                positions: 2,
                copies: 5
            }
        );
        let file = std::fs::read_to_string(&path)?;
        assert!(!file.contains("Do not export decks"));
        assert!(!file.contains("Synthetic Oracle text"));

        let csv = CollectionCsv::from_file(&path)?;
        let mut target = Store::open(&temp.path().join("to.sqlite3"))?;
        target.cache_full_set(catalog.clone())?;
        target.import_collection_csv(Uuid::new_v4(), &csv)?;
        assert_eq!(target.copies()?, source.copies()?);
        assert!(target.copies()?.contains(&official));
        let unknown = target.set_catalog("")?.context("setless cards")?;
        let [printing] = unknown.catalog.printings.as_slice() else {
            anyhow::bail!("one setless card expected");
        };
        assert_eq!(printing.name, "Лес, \"Туман\"");
        assert_eq!(printing.collector_number(), None);
        assert!(target.decks()?.is_empty());

        let mut offline = Store::open(&temp.path().join("offline.sqlite3"))?;
        offline.import_collection_csv(Uuid::new_v4(), &csv)?;
        let saved = offline.set_catalog("demo")?.context("offline set")?;
        let [printing] = saved.catalog.printings.as_slice() else {
            anyhow::bail!("one uncached card expected");
        };
        assert!(printing.is_manual());
        assert_eq!(printing.collector_number(), Some("47a"));
        assert!(offline.copies()?.iter().any(|entry| {
            entry.language == official.language
                && entry.finish == official.finish
                && entry.quantity == official.quantity
        }));
        Ok(())
    }

    #[test]
    fn import_is_additive_atomic_and_retry_safe() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(&temp.path().join("cards.sqlite3"))?;
        let csv = CollectionCsv::parse(b"name,finish,language,quantity\nOne,nonfoil,en,600000\n")?;
        let batch = Uuid::new_v4();
        assert_eq!(store.import_collection_csv(batch, &csv)?, Receipt::Added);
        assert_eq!(
            store.import_collection_csv(batch, &csv)?,
            Receipt::Duplicate
        );
        let existing = store.copies()?;
        let fails = CollectionCsv::parse(
            b"name,finish,language,quantity,set\nTwo,etched,de,2,other\nOne,nonfoil,en,600000,\n",
        )?;
        let retry = Uuid::new_v4();
        let error = store.import_collection_csv(retry, &fails).unwrap_err();
        assert_eq!(error.downcast_ref::<CsvError>(), Some(&CsvError::Row(3)));
        assert_eq!(store.copies()?, existing);
        assert!(store.set_catalog("other")?.is_none());
        let corrected = CollectionCsv::parse(b"name,finish,language,quantity\nOne,nonfoil,en,2\n")?;
        assert!(store.import_collection_csv(batch, &corrected).is_err());
        assert_eq!(
            store.import_collection_csv(retry, &corrected)?,
            Receipt::Added
        );
        assert_eq!(
            store
                .copies()?
                .first()
                .context("merged inventory")?
                .quantity,
            600_002
        );
        Ok(())
    }

    #[test]
    fn validation_reports_invalid_headers_and_row_numbers() {
        for header in [
            "name,language,finish",
            "name,language,finish,quantity,quantity",
            "name,language,finish,quantity,unknown",
        ] {
            let error = CollectionCsv::parse(header.as_bytes()).unwrap_err();
            assert_eq!(error.downcast_ref::<CsvError>(), Some(&CsvError::Header));
        }
        for row in [
            "One,en,other,1,,",
            "One,en,foil,zero,,",
            "One,en,foil,0,,",
            "One,en,foil,1,aa,not-an-id",
            "One,en,foil,1,,e309cb59-c370-480e-9205-c66dd1c2b573",
        ] {
            let csv = format!("name,language,finish,quantity,set,scryfall_id\n{row}\n");
            let error = CollectionCsv::parse(csv.as_bytes()).unwrap_err();
            assert_eq!(error.downcast_ref::<CsvError>(), Some(&CsvError::Row(2)));
        }
    }

    #[test]
    fn empty_export_has_headers_and_no_copies() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut db = Store::open(&temp.path().join("cards.sqlite3"))?;
        let mut bytes = Vec::new();
        assert_eq!(export(&mut db, &mut bytes)?, CsvCounts::default());
        assert_eq!(CollectionCsv::parse(&bytes)?.counts(), CsvCounts::default());
        Ok(())
    }
}
