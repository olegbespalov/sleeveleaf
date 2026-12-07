use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use unic_langid::LanguageIdentifier;

const ENGLISH: &str = include_str!("../locales/en.ftl");
const GERMAN: &str = include_str!("../locales/de.ftl");
const RUSSIAN: &str = include_str!("../locales/ru.ftl");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiLanguage {
    #[default]
    English,
    German,
    Russian,
}

impl UiLanguage {
    pub const OPTIONS: [Self; 3] = [Self::English, Self::German, Self::Russian];

    pub fn from_setting(value: &str) -> Self {
        Self::OPTIONS
            .into_iter()
            .find(|language| language.code() == value)
            .unwrap_or_default()
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::German => "de",
            Self::Russian => "ru",
        }
    }

    // Keep the choices recognizable even when the current UI language is unfamiliar.
    pub fn autonym(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::German => "Deutsch",
            Self::Russian => "Русский",
        }
    }
}

pub struct I18n {
    ui_language: UiLanguage,
    english: FluentBundle<FluentResource>,
    translation: Option<FluentBundle<FluentResource>>,
}

impl Default for I18n {
    fn default() -> Self {
        Self::new(UiLanguage::default())
    }
}

#[expect(
    clippy::expect_used,
    reason = "Only bundled locale identifiers and catalogs validated by tests are used"
)]
fn bundle(locale: &str, data: &str) -> FluentBundle<FluentResource> {
    let id: LanguageIdentifier = locale.parse().expect("valid locale identifier");
    let mut bundle = FluentBundle::new(vec![id]);
    bundle
        .add_resource(FluentResource::try_new(data.into()).expect("valid Fluent catalog"))
        .expect("unique translation keys");
    bundle
}

impl I18n {
    pub fn new(ui_language: UiLanguage) -> Self {
        let translation = match ui_language {
            UiLanguage::English => None,
            UiLanguage::German => Some(bundle(ui_language.code(), GERMAN)),
            UiLanguage::Russian => Some(bundle(ui_language.code(), RUSSIAN)),
        };
        Self {
            ui_language,
            english: bundle(UiLanguage::English.code(), ENGLISH),
            translation,
        }
    }

    pub fn ui_language(&self) -> UiLanguage {
        self.ui_language
    }

    pub fn decimal_separator(&self) -> char {
        match self.ui_language {
            UiLanguage::English => '.',
            UiLanguage::German | UiLanguage::Russian => ',',
        }
    }

    pub fn t(&self, key: &str) -> String {
        self.format(key, None)
    }

    pub fn format(&self, key: &str, args: Option<&FluentArgs<'_>>) -> String {
        self.translation
            .iter()
            .chain(std::iter::once(&self.english))
            .find_map(|b| {
                let pattern = b.get_message(key)?.value()?;
                let mut errors = Vec::new();
                let formatted = b.format_pattern(pattern, args, &mut errors);
                errors.is_empty().then(|| formatted.into_owned())
            })
            .unwrap_or_else(|| {
                debug_assert!(false, "missing or invalid Fluent message: {key}");
                self.english
                    .get_message("unavailable")
                    .and_then(|m| m.value())
                    .map(|p| {
                        self.english
                            .format_pattern(p, None, &mut vec![])
                            .into_owned()
                    })
                    .unwrap_or_default()
            })
    }

    pub fn language(&self, code: &str) -> String {
        let key = match code {
            "en" => "lang-en",
            "de" => "lang-de",
            "fr" => "lang-fr",
            "es" => "lang-es",
            "it" => "lang-it",
            "pt" => "lang-pt",
            "ja" => "lang-ja",
            "ko" => "lang-ko",
            "ru" => "lang-ru",
            "zhs" => "lang-zhs",
            "zht" => "lang-zht",
            "he" => "lang-he",
            "la" => "lang-la",
            "grc" => "lang-grc",
            "ar" => "lang-ar",
            "sa" => "lang-sa",
            "ph" => "lang-ph",
            "qya" => "lang-qya",
            _ => return code.to_owned(),
        };
        self.t(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_is_default_and_fallback_per_message() {
        let default = I18n::default();
        assert_eq!(default.t("app-name"), "Sleeveleaf");
        let localized = I18n {
            translation: Some(bundle("de", "collection = Sammlung")),
            ..default
        };
        assert_eq!(localized.t("collection"), "Sammlung");
        assert_eq!(localized.t("sets"), "Sets");
        let mut args = FluentArgs::new();
        args.set("count", 1);
        assert!(
            localized
                .format("copy-count", Some(&args))
                .ends_with("copy")
        );
        args.set("count", 3);
        assert!(
            localized
                .format("copy-count", Some(&args))
                .ends_with("copies")
        );
    }

    #[test]
    fn bundled_translations_cover_every_english_message() {
        let keys = ENGLISH.lines().filter_map(|line| {
            line.split_once(" =")
                .map(|(key, _)| key)
                .filter(|key| !key.contains(char::is_whitespace))
        });
        for language in [UiLanguage::German, UiLanguage::Russian] {
            let l = I18n::new(language);
            let translation = l.translation.as_ref().unwrap();
            for key in keys.clone() {
                assert!(
                    translation
                        .get_message(key)
                        .and_then(|m| m.value())
                        .is_some(),
                    "missing translation for {key} in {language:?}"
                );
            }
        }
    }

    #[test]
    fn translation_uses_its_own_plural_rules() {
        let german = I18n::new(UiLanguage::German);
        let russian = I18n::new(UiLanguage::Russian);
        let copies = |language: &I18n, count: u32| {
            let mut args = FluentArgs::new();
            args.set("count", count);
            language
                .format("copy-count", Some(&args))
                .replace(['\u{2068}', '\u{2069}'], "")
        };
        assert_eq!(copies(&german, 1), "1 Exemplar");
        assert_eq!(copies(&german, 2), "2 Exemplare");
        assert_eq!(copies(&russian, 21), "21 экземпляр");
        assert_eq!(copies(&russian, 22), "22 экземпляра");
        assert_eq!(copies(&russian, 25), "25 экземпляров");
    }
}
