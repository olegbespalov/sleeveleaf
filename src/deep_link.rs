use crate::catalog::{ManualFinish, language_key};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

const SCHEME: &str = "sleeveleaf://";
const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Debug, PartialEq, Eq)]
pub enum DeepLink {
    Set(String),
    Card {
        set: String,
        number: String,
        finish: String,
    },
    Variant {
        set: String,
        number: String,
        finish: ManualFinish,
        language: String,
    },
}

impl DeepLink {
    pub fn parse(uri: &str) -> Option<Self> {
        let mut path = uri.strip_prefix(SCHEME)?.split('/');
        let kind = path.next()?;
        let set = path.next()?;
        if !valid_set(set) {
            return None;
        }
        let set = set.to_ascii_lowercase();
        let target = match kind {
            "set" => Self::Set(set),
            "card" | "variant" => {
                let number = decode_segment(path.next()?)?;
                let finish = path.next()?;
                if !valid_card(&number, finish) {
                    return None;
                }
                if kind == "variant" {
                    let language = decode_segment(path.next()?)?;
                    if !valid_language(&language) {
                        return None;
                    }
                    Self::Variant {
                        set,
                        number,
                        finish: ManualFinish::ALL.into_iter().find(|f| f.key() == finish)?,
                        language,
                    }
                } else {
                    Self::Card {
                        set,
                        number,
                        finish: finish.into(),
                    }
                }
            }
            _ => return None,
        };
        path.next().is_none().then_some(target)
    }

    pub fn set_url(set: &str) -> Option<String> {
        valid_set(set).then(|| format!("{SCHEME}set/{set}"))
    }

    pub fn card_url(set: &str, number: &str, finish: &str) -> Option<String> {
        (valid_set(set) && valid_card(number, finish)).then(|| {
            let number = utf8_percent_encode(number, PATH_SEGMENT);
            format!("{SCHEME}card/{set}/{number}/{finish}")
        })
    }

    pub fn variant_url(
        set: &str,
        number: &str,
        finish: ManualFinish,
        language: &str,
    ) -> Option<String> {
        let finish = finish.key();
        (valid_set(set) && valid_card(number, finish) && valid_language(language)).then(|| {
            let number = utf8_percent_encode(number, PATH_SEGMENT);
            let language = utf8_percent_encode(language, PATH_SEGMENT);
            format!("{SCHEME}variant/{set}/{number}/{finish}/{language}")
        })
    }
}

fn decode_segment(segment: &str) -> Option<String> {
    let value = percent_decode_str(segment).decode_utf8().ok()?;
    utf8_percent_encode(&value, PATH_SEGMENT)
        .to_string()
        .eq_ignore_ascii_case(segment)
        .then(|| value.into_owned())
}

fn valid_language(language: &str) -> bool {
    !matches!(language, "." | "..") && language_key(language).as_deref() == Some(language)
}

fn valid_set(set: &str) -> bool {
    (2..=8).contains(&set.len()) && set.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn valid_card(number: &str, finish: &str) -> bool {
    !matches!(number.trim(), "" | "." | "..")
        && number.len() <= 256
        && !number.chars().any(char::is_control)
        && ManualFinish::ALL.iter().any(|value| value.key() == finish)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_set_and_round_trips_a_collector_number_with_reserved_characters() {
        assert_eq!(
            DeepLink::parse("sleeveleaf://set/DSK"),
            Some(DeepLink::Set("dsk".into()))
        );
        let uri = "sleeveleaf://card/dsk/A-123%E2%98%85%2F2/etched";
        assert_eq!(
            DeepLink::card_url("dsk", "A-123★/2", "etched").as_deref(),
            Some(uri)
        );
        assert_eq!(
            DeepLink::parse(uri),
            Some(DeepLink::Card {
                set: "dsk".into(),
                number: "A-123★/2".into(),
                finish: "etched".into(),
            })
        );
    }

    #[test]
    fn variant_links_round_trip_actual_owned_language_labels() {
        let uri = "sleeveleaf://variant/demo/47a/nonfoil/custom%20%2F%20deutsch";
        assert_eq!(
            DeepLink::variant_url("demo", "47a", ManualFinish::Nonfoil, "custom / deutsch")
                .as_deref(),
            Some(uri)
        );
        assert_eq!(
            DeepLink::parse(uri),
            Some(DeepLink::Variant {
                set: "demo".into(),
                number: "47a".into(),
                finish: ManualFinish::Nonfoil,
                language: "custom / deutsch".into(),
            })
        );
    }

    #[test]
    fn rejects_other_actions_and_malformed_targets() {
        for uri in [
            "https://set/dsk",
            "sleeveleaf://add/dsk/123/foil",
            "sleeveleaf://set/../../dsk",
            "sleeveleaf://set/dsk?foo=bar",
            "sleeveleaf://card/dsk/123",
            "sleeveleaf://card/dsk/123/unknown",
            "sleeveleaf://card/dsk/123/foil/extra",
            "sleeveleaf://card/dsk/%00/foil",
            "sleeveleaf://card/dsk/%ZZ/foil",
            "sleeveleaf://card/dsk/%FF/foil",
            "sleeveleaf://variant/dsk/123/foil/",
            "sleeveleaf://variant/dsk/123/foil/de/extra",
            "sleeveleaf://variant/dsk/123/foil/%00",
        ] {
            assert_eq!(DeepLink::parse(uri), None, "{uri}");
        }
        assert!(DeepLink::card_url("", "123", "foil").is_none());
        assert!(DeepLink::card_url("dsk", "", "foil").is_none());
    }
}
