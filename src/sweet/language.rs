use std::sync::LazyLock;

use glacier_commons::{game::GlacierGame, metadata::LanguageCode};

macro_rules! languages {
    ($($code:literal),* $(,)?) => {
        LazyLock::new(|| {
            vec![$(LanguageCode::try_from($code).expect("invalid built-in language code")),*]
        })
    };
}

static H2016_LANGUAGES: LazyLock<Vec<LanguageCode>> =
    languages!["xx", "en", "fr", "it", "de", "es", "ru", "mx", "br", "pl", "cn", "jp",];

static H2_LANGUAGES: LazyLock<Vec<LanguageCode>> =
    languages!["xx", "en", "fr", "it", "de", "es", "ru", "mx", "br", "pl", "cn", "jp", "tc",];

static H3_LANGUAGES: LazyLock<Vec<LanguageCode>> =
    languages!["xx", "en", "fr", "it", "de", "es", "ru", "cn", "tc", "jp",];

static KNT_LANGUAGES: LazyLock<Vec<LanguageCode>> = languages![
    "xx", "en", "fr", "it", "de", "es", "ru", "mx", "br", "pl", "cn", "jp", "tc", "ko", "tr", "uk",
];

/// A snapshot of the languages used by the retail build of `game`, as of this version of the library.
///
/// Languages can be added/removed in updates, and this list is **NOT** guaranteed to keep up.
/// Prefer reading the languages from the game itself:
/// - `AvailableTextLocales` in `thumbs.dat` (with `xx` prepended) would work in a pinch for WOA, or;
/// - `[assembly:/_glacier/ini/languages.ini].ini` for KNT.
///
/// This should only ever be used as a fallback.
pub fn retail_languages(game: GlacierGame) -> &'static [LanguageCode] {
    match game {
        GlacierGame::H1 => &H2016_LANGUAGES,
        GlacierGame::H2 => &H2_LANGUAGES,
        GlacierGame::H3 => &H3_LANGUAGES,
        GlacierGame::FL => &KNT_LANGUAGES,
    }
}
