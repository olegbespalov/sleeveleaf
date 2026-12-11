use super::TypeFilter;
use crate::catalog::{CardClassification, CardType, normalize};
use anyhow::{Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CardProperties {
    /// Exact subtype on a card face, case-insensitive.
    pub subtype: Option<String>,
    /// Exact keyword from the saved card metadata, case-insensitive.
    pub keyword: Option<String>,
    /// Inclusive range for the card's mana value.
    pub mana_value: Option<NumberRange>,
    /// Inclusive range or "variable" for the printed power.
    pub power: Option<StatFilter>,
    /// Inclusive range or "variable" for the printed toughness.
    pub toughness: Option<StatFilter>,
}

impl CardProperties {
    pub fn active(&self) -> bool {
        self.subtype.is_some()
            || self.keyword.is_some()
            || self.mana_value.is_some()
            || self.power.is_some()
            || self.toughness.is_some()
    }

    pub fn is_valid(&self) -> bool {
        [&self.subtype, &self.keyword]
            .into_iter()
            .all(|label| label.as_ref().is_none_or(|s| !s.trim().is_empty()))
            && self.mana_value.is_none_or(|bounds| {
                bounds.is_valid()
                    && bounds.min.is_none_or(|min| min >= 0.0)
                    && bounds.max.is_none_or(|max| max >= 0.0)
            })
            && [self.power, self.toughness].into_iter().all(|stat| {
                if let Some(StatFilter::Range(bounds)) = stat {
                    bounds.is_valid()
                } else {
                    true
                }
            })
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.is_valid(),
            "Provide nonempty labels and at least one valid bound per range, with min no greater than max. Mana value cannot be negative."
        );
        Ok(())
    }

    pub(super) fn matches(
        &self,
        classification: &CardClassification,
        card_type: TypeFilter,
    ) -> bool {
        fn same_label(saved: &str, wanted: &str) -> bool {
            saved.eq_ignore_ascii_case(wanted.trim()) || normalize(saved) == normalize(wanted)
        }

        self.keyword.as_ref().is_none_or(|wanted| {
            classification
                .keywords
                .as_ref()
                .is_some_and(|keywords| keywords.iter().any(|keyword| same_label(keyword, wanted)))
        }) && self.mana_value.is_none_or(|bounds| {
            classification
                .mana_value
                .as_ref()
                .and_then(serde_json::Number::as_f64)
                .is_some_and(|value| bounds.contains(value))
        }) && ((self.subtype.is_none() && self.power.is_none() && self.toughness.is_none())
            || classification.faces.as_ref().is_some_and(|faces| {
                faces.iter().any(|face| {
                    let type_matches = card_type == TypeFilter::Any
                        || face.types.as_ref().is_some_and(|types| {
                            card_type
                                .accepts(&CardType::from_type_lines([types.type_line.as_str()]))
                        });
                    type_matches
                        && self.subtype.as_ref().is_none_or(|wanted| {
                            face.types.as_ref().is_some_and(|types| {
                                types
                                    .subtypes
                                    .iter()
                                    .any(|subtype| same_label(subtype, wanted))
                            })
                        })
                        && self
                            .power
                            .is_none_or(|stat| stat.matches(face.power.as_deref()))
                        && self
                            .toughness
                            .is_none_or(|stat| stat.matches(face.toughness.as_deref()))
                })
            }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NumberRange {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl NumberRange {
    fn is_valid(self) -> bool {
        (self.min.is_some() || self.max.is_some())
            && self.min.is_none_or(f64::is_finite)
            && self.max.is_none_or(f64::is_finite)
            && self.min.zip(self.max).is_none_or(|(min, max)| min <= max)
    }

    fn contains(self, value: f64) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatFilter {
    Variable,
    #[serde(untagged)]
    Range(NumberRange),
}

impl StatFilter {
    fn matches(self, value: Option<&str>) -> bool {
        value.is_some_and(|value| match self {
            Self::Variable => value.contains(['*', '?']),
            Self::Range(bounds) => numeric_stat(value).is_some_and(|n| bounds.contains(n)),
        })
    }
}

fn numeric_stat(value: &str) -> Option<f64> {
    if let Some(whole) = value.strip_suffix('½') {
        let digits = whole.trim_start_matches(['-', '+']);
        let base = if digits.is_empty() {
            0.0
        } else {
            digits.parse::<f64>().ok()?
        };
        let half = base + 0.5;
        return Some(if whole.starts_with('-') { -half } else { half });
    }
    value.parse().ok().filter(|n: &f64| n.is_finite())
}
