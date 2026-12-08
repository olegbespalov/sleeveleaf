//! Offline, ranked search over pre-normalized labels and owned card finishes.
use crate::{
    album::{FinishCard, OwnedPrintings},
    catalog::{Catalog, normalize, number_key},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Rank {
    Identifier,
    Exact,
    Prefix,
    Substring,
    Terms,
    Typo(usize),
}

pub struct Query {
    key: TextKey,
    number: String,
    set_number: Option<String>,
}

impl Query {
    pub fn new(input: &str) -> Self {
        let key = TextKey::new(input);
        let set_number = key.text.split_once(' ').map(|(_, rest)| number_key(rest));
        Self {
            key,
            number: number_key(input),
            set_number,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.key.text.is_empty()
    }
}

pub struct TextKey {
    text: String,
    // Prepared once for typo checks. Byte slices handle exact and prefix
    // matches, while edits count Unicode characters rather than bytes.
    words: Vec<(String, Vec<char>)>,
}

impl TextKey {
    pub fn new(label: &str) -> Self {
        let label = normalize(label);
        let words: Vec<_> = label
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| (word.to_owned(), word.chars().collect()))
            .collect();
        Self {
            text: words
                .iter()
                .map(|(word, _)| word.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            words,
        }
    }

    pub fn rank(&self, query: &Query) -> Option<Rank> {
        let q = &query.key;
        if q.text.is_empty() {
            return None;
        }
        if self.text == q.text {
            return Some(Rank::Exact);
        }
        if self.text.starts_with(&q.text) {
            return Some(Rank::Prefix);
        }
        if self.text.contains(&q.text) {
            return Some(Rank::Substring);
        }
        let mut edits = 0;
        for (term, chars) in &q.words {
            if self.words.iter().any(|(word, _)| word.starts_with(term)) {
                continue;
            }
            if chars.len() < 4
                || !chars.iter().all(|c| c.is_alphabetic())
                || !self.words.iter().any(|(_, word)| {
                    // A partially typed word can itself have a typo, such
                    // as "ligth" while searching for "Lightning".
                    (chars.len() - 1..=chars.len() + 1)
                        .filter_map(|len| word.get(..len))
                        .any(|prefix| one_edit(prefix, chars))
                })
            {
                return None;
            }
            edits += 1;
        }
        Some(if edits == 0 {
            Rank::Terms
        } else {
            Rank::Typo(edits)
        })
    }
}

/// One insertion, deletion, substitution or adjacent transposition.
fn one_edit(a: &[char], b: &[char]) -> bool {
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    match (a.get(same..), b.get(same..)) {
        (Some([_, tail @ ..]), Some(rest)) if a.len() > b.len() => tail == rest,
        (Some(rest), Some([_, tail @ ..])) if a.len() < b.len() => tail == rest,
        (Some([a, b, tail @ ..]), Some([c, d, rest @ ..])) if a == d && b == c => tail == rest,
        (Some([_, tail @ ..]), Some([_, rest @ ..])) => tail == rest,
        _ => false,
    }
}

pub struct CardKey {
    names: Vec<TextKey>,
    code: String,
    number: Option<String>,
}

impl CardKey {
    /// Build keys in the same order as the finish rows, sharing aliases among
    /// finishes. Visit each cached set only once, keeping only names for its
    /// matched owned positions. Known printed names need not be owned.
    pub fn for_rows<'a>(rows: &[FinishCard<'a>], index: &OwnedPrintings) -> Vec<Option<Arc<Self>>> {
        type Names<'a> = HashMap<&'a str, (&'a FinishCard<'a>, HashSet<&'a str>)>;
        let mut sets = HashMap::<&str, (&Catalog, Names<'_>)>::new();
        for row in rows {
            sets.entry(&row.catalog.code)
                .or_insert_with(|| (row.catalog, HashMap::new()))
                .1
                .entry(&row.printing.number)
                .or_insert_with(|| (row, HashSet::new()));
        }
        let mut keys = HashMap::new();
        for (code, (catalog, mut numbers)) in sets {
            for printing in index.printings(catalog) {
                if let Some((_, names)) = numbers.get_mut(printing.number.as_str()) {
                    names.insert(printing.name.as_str());
                    names.extend(printing.printed_name.as_deref());
                }
            }
            let code_key = normalize(code);
            for (number, (row, names)) in numbers {
                keys.insert(
                    (code, number),
                    Arc::new(Self {
                        names: names.into_iter().map(TextKey::new).collect(),
                        code: code_key.clone(),
                        number: row.printing.collector_number().map(number_key),
                    }),
                );
            }
        }
        rows.iter()
            .map(|row| {
                keys.get(&(row.catalog.code.as_str(), row.printing.number.as_str()))
                    .cloned()
            })
            .collect()
    }

    pub fn rank(&self, query: &Query) -> Option<Rank> {
        if query.is_empty() {
            return None;
        }
        if self.number.as_deref().is_some_and(|number| {
            number == query.number
                || (!self.code.is_empty()
                    && query
                        .key
                        .words
                        .first()
                        .is_some_and(|(first, _)| first == &self.code)
                    && query.set_number.as_deref() == Some(number))
        }) {
            return Some(Rank::Identifier);
        }
        if !self.code.is_empty() && query.key.text == self.code {
            return Some(Rank::Terms);
        }
        self.names.iter().filter_map(|key| key.rank(query)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_names_rank_ahead_of_prefixes_and_typos() {
        let query = Query::new("Magic Bolt");
        assert!(TextKey::new("Magic Bolt").rank(&query) < TextKey::new("Magic Bolts").rank(&query));
        assert!(TextKey::new("Magic Bolts").rank(&query) < TextKey::new("Magci Bolt").rank(&query));
        for query in [
            "ligth bolt",
            "lightnig bolt",
            "lightninx bolt",
            "light bolt",
        ] {
            assert!(
                TextKey::new("Lightning Bolt")
                    .rank(&Query::new(query))
                    .is_some(),
                "{query}"
            );
        }
        assert!(
            TextKey::new("Настройки")
                .rank(&Query::new("насторйки"))
                .is_some()
        );
        assert!(
            TextKey::new("Night Watch")
                .rank(&Query::new("watch nig"))
                .is_some()
        );
        assert_eq!(TextKey::new("Stone Garden").rank(&Query::new("bolt")), None);
    }
}
