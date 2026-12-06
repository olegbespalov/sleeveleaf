use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Printing {
    pub id: String,
    pub set: String,
    pub number: String,
    pub name: String,
    pub printed_name: Option<String>,
    pub lang: String,
    pub finishes: Vec<String>,
    pub image: Option<String>,
    pub marketplace_id: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Catalog {
    pub code: String,
    pub name: String,
    pub printings: Vec<Printing>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub printing_id: String,
    pub language: String,
    pub finish: String,
    pub quantity: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub id: uuid::Uuid,
    pub set: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    ExactNumber,
    ExactName,
    PartialName,
}

pub fn normalize(s: &str) -> String {
    s.trim().nfkc().flat_map(char::to_lowercase).collect()
}

pub fn language_key(s: &str) -> Option<String> {
    let v = normalize(s);
    (!v.is_empty() && v.chars().count() <= 64 && !v.chars().any(char::is_control)).then_some(v)
}

fn number_key(s: &str) -> String {
    let n = normalize(s);
    let n = n.trim_start_matches('#');
    let digits = n.bytes().take_while(u8::is_ascii_digit).count();
    let zeroes = n.bytes().take_while(|&b| b == b'0').count();
    n[zeroes.min(digits.saturating_sub(1))..].to_owned()
}

pub fn number_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(n: &str) -> (Option<u32>, &str) {
        let i = n.bytes().take_while(u8::is_ascii_digit).count();
        (n[..i].parse().ok(), &n[i..])
    }
    let (a_num, a_end) = parts(a);
    let (b_num, b_end) = parts(b);
    a_num.cmp(&b_num).then_with(|| a_end.cmp(b_end))
}

impl Printing {
    pub fn display_name(&self) -> &str {
        self.printed_name.as_deref().unwrap_or(&self.name)
    }

    pub fn matches(&self, query: &str) -> Option<Match> {
        if query.is_empty() {
            return Some(Match::PartialName);
        }
        let name = normalize(&self.name);
        let printed = normalize(self.display_name());
        if number_key(&self.number) == number_key(query) {
            Some(Match::ExactNumber)
        } else if name == query || printed == query {
            Some(Match::ExactName)
        } else if name.contains(query) || printed.contains(query) {
            Some(Match::PartialName)
        } else {
            None
        }
    }
}

impl Catalog {
    pub fn printing(&self, id: &str) -> Option<&Printing> {
        self.printings.iter().find(|p| p.id == id)
    }

    // One representative per collector number. A localized exact match wins over
    // a different language; English is a predictable fallback for manual entry.
    pub fn numbers(&self, language: &str) -> Vec<&Printing> {
        let mut best = std::collections::BTreeMap::<&str, &Printing>::new();
        let rank = |p: &Printing| (p.lang != language, p.lang != "en", p.image.is_none());
        for p in &self.printings {
            best.entry(&p.number)
                .and_modify(|q| {
                    if rank(p) < rank(q) {
                        *q = p;
                    }
                })
                .or_insert(p);
        }
        let mut rows: Vec<_> = best.into_values().collect();
        rows.sort_by(|a, b| number_cmp(&a.number, &b.number));
        rows
    }

    pub fn candidates(&self, input: &str, language: &str) -> Vec<&Printing> {
        let query = normalize(input);
        if query.is_empty() {
            return Vec::new();
        }
        let mut scores = std::collections::HashMap::<&str, u8>::new();
        for p in &self.printings {
            let Some(m) = p.matches(&query) else { continue };
            let score = match m {
                Match::ExactNumber => 0,
                Match::ExactName => 1,
                Match::PartialName => 2,
            };
            scores
                .entry(&p.number)
                .and_modify(|q| *q = (*q).min(score))
                .or_insert(score);
        }
        let mut hits: Vec<_> = self
            .numbers(language)
            .into_iter()
            .filter_map(|p| scores.get(p.number.as_str()).map(|&score| (score, p)))
            .collect();
        let exact = hits.iter().map(|(score, _)| *score).min();
        if matches!(exact, Some(0 | 1)) {
            hits.retain(|(score, _)| Some(*score) == exact);
        }
        hits.into_iter().map(|(_, p)| p).collect()
    }
}

#[cfg(test)]
pub mod fixture {
    use super::*;
    pub fn catalog() -> Catalog {
        let make = |id: &str, lang: &str, name: &str, number: &str| Printing {
            id: id.into(),
            set: "demo".into(),
            number: number.into(),
            name: "Paper Lantern".into(),
            printed_name: Some(name.into()),
            lang: lang.into(),
            finishes: vec!["nonfoil".into(), "foil".into()],
            image: None,
            marketplace_id: Some(19),
        };
        Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            printings: vec![
                make("en-47a", "en", "Paper Lantern", "47a"),
                make("ja-47a", "ja", "紙のランタン", "47a"),
                make("de-47a", "de", "Papierlaterne", "47a"),
                make("en-122", "en", "Winter Lantern", "122"),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multilingual_search_and_exact_suffix() {
        let c = fixture::catalog();
        assert_eq!(c.numbers("ja").len(), 2);
        assert_eq!(c.candidates("#００４７ａ", "ja")[0].id, "ja-47a");
        assert_eq!(c.candidates("紙のランタン", "de")[0].id, "de-47a");
        assert!(c.candidates("47", "en").is_empty());
        assert_eq!(c.candidates("lantern", "en").len(), 2);
        assert_eq!(
            language_key("  Ancient Greek  ").as_deref(),
            Some("ancient greek")
        );
    }
}
