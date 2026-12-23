use glacier_commons::{
    game::GlacierGame,
    metadata::{LanguageCode, ResourceMetadata, ResourceType, RuntimeID},
};

use crate::match_sweet_resource_type;
use crate::sweet::hashlist::{GameView, SweetHashList};
use crate::sweet::{Rebuilt, SweetError, SweetResource, SweetResult, SweetWarning};
use crate::util::cipher::{xtea_decrypt, xtea_encrypt};

fn log_warning(id: RuntimeID, w: SweetWarning) {
    log::warn!("{id}: {w}");
}

/// Settings that change how resources are converted and rebuilt.
///
/// Set only what you need and leave the rest to `..Default::default()`,
/// so new options don't break your code.
#[derive(Clone, Copy, Debug, Default)]
pub struct SweetOptions {
    /// \[DLGE\] Write Random weights as exact hex strings instead of rounded floats.
    pub hex_precision: bool,
    /// \[LOCR, H2016 only\] Use the symmetric cipher when rebuilding instead of XTEA.
    /// Conversions automagically fallback to the symmetric cipher on relevant platforms.
    pub symmetric: bool,
    /// What converting and rebuilding do with languages that aren't in the language list.
    pub unknown_languages: UnknownLanguages,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnknownLanguages {
    /// Fail, since it usually means the wrong game or language list (the default).
    #[default]
    Error,
    /// Drop them with a warning (for porting resources between games).
    Drop,
}

#[derive(Clone, Copy)]
pub struct SweetContext<'a> {
    hashlist: &'a SweetHashList,
    hashes: GameView<'a>,
    game: GlacierGame,
    languages: &'a [LanguageCode],
    options: SweetOptions,
    warn: &'a (dyn Fn(RuntimeID, SweetWarning) + Sync), // Copy + Sync, so the static assert still holds
}

// Batch conversion shares one context across threads.
// This "static assert" fails at compile time if that ever breaks.
const _: fn() = || {
    fn assert_sync<T: Sync>() {}
    assert_sync::<SweetContext>();
};

impl<'a> SweetContext<'a> {
    pub fn new(
        hashlist: &'a SweetHashList,
        game: GlacierGame,
        languages: &'a [LanguageCode],
    ) -> Self {
        Self {
            hashlist,
            hashes: hashlist.for_game(game),
            game,
            languages,
            options: SweetOptions::default(),
            warn: &log_warning,
        }
    }

    pub fn convert<T: SweetResource>(
        &self,
        data: &[u8],
        metadata: &ResourceMetadata,
    ) -> SweetResult<T> {
        T::convert(self, data, metadata).map_err(|e| e.in_resource(T::RESOURCE_TYPE, metadata.id))
    }

    pub fn rebuild<T: SweetResource>(&self, res: &T) -> SweetResult<Rebuilt> {
        res.rebuild(self)
            .map_err(|e| e.in_resource(T::RESOURCE_TYPE, res.id()))
    }

    /// Upgrades a legacy HMLanguages [@since v1.0.0] JSON for `resource_type` to
    /// the corresponding Sweet Resource.
    pub fn upgrade_json(
        &self,
        resource_type: ResourceType,
        json: &str,
    ) -> SweetResult<Option<String>> {
        match_sweet_resource_type!(
            resource_type,
            |R| R::upgrade(self, json)?.map(|r| serde_json::to_string(&r)).transpose().map_err(Into::into),
            _ => Err(SweetError::UnsupportedResourceType(resource_type))
        )
    }

    pub fn with_game_and_languages(self, game: GlacierGame, languages: &'a [LanguageCode]) -> Self {
        Self {
            game,
            hashes: self.hashlist.for_game(game),
            languages,
            ..self
        }
    }

    /// This context with only the game's first `count` languages.
    /// Older versions of a resource can hold a subset of the game's languages.
    pub(crate) fn with_language_count(&self, count: usize) -> Self {
        Self {
            languages: &self.languages[..count.min(self.languages.len())],
            ..*self
        }
    }

    /// The context for reading a file that stores `found` languages by position.
    /// Fewer than the game has is fine (usually an older version of the resource),
    /// however more is an error, or with [`UnknownLanguages::Drop`] a warning, and
    /// the extras are skipped.
    pub(crate) fn for_language_count(&self, id: RuntimeID, found: usize) -> SweetResult<Self> {
        let expected = self.languages.len();
        if found > expected {
            match self.options.unknown_languages {
                UnknownLanguages::Error => {
                    return Err(SweetError::LanguageCountMismatch { found, expected })
                }
                UnknownLanguages::Drop => {
                    self.warn(id, SweetWarning::ExtraLanguages { found, expected })
                }
            }
        }
        Ok(self.with_language_count(found))
    }

    pub fn with_options(self, options: SweetOptions) -> Self {
        Self { options, ..self }
    }

    pub fn with_warnings(self, warn: &'a (dyn Fn(RuntimeID, SweetWarning) + Sync)) -> Self {
        Self { warn, ..self }
    }

    pub(crate) fn warn(&self, id: RuntimeID, w: SweetWarning) {
        (self.warn)(id, w)
    }

    pub(crate) fn game(&self) -> GlacierGame {
        self.game
    }

    pub(crate) fn hex_precision(&self) -> bool {
        self.options.hex_precision
    }

    pub(crate) fn symmetric(&self) -> bool {
        self.options.symmetric && self.game == GlacierGame::H1
    }

    pub(crate) fn hashes(&self) -> GameView<'a> {
        self.hashes
    }

    /// The game's languages, in order. A language's position is its index in resources,
    /// so this must exactly match the game.
    pub fn languages(&self) -> &'a [LanguageCode] {
        self.languages
    }

    /// Fails on the first language that isn't in the language map, whatever the options say.
    /// For languages that must exist, such as ones a resource refers to.
    pub(crate) fn require_languages<'l>(
        &self,
        languages: impl IntoIterator<Item = &'l LanguageCode>,
    ) -> SweetResult<()> {
        match languages.into_iter().find(|l| !self.languages.contains(l)) {
            Some(&unknown) => Err(SweetError::UnknownLanguage(unknown)),
            None => Ok(()),
        }
    }

    /// Checks the languages a resource has data for. Ones not in the language map fail, or with
    /// [`UnknownLanguages::Drop`] are reported as warnings.
    /// Callers only ever keep the map's languages, so the data of any others is left out.
    pub(crate) fn check_languages<'l>(
        &self,
        id: RuntimeID,
        languages: impl IntoIterator<Item = &'l LanguageCode>,
    ) -> SweetResult<()> {
        let unknown = languages
            .into_iter()
            .filter(|l| !self.languages.contains(l));
        match self.options.unknown_languages {
            UnknownLanguages::Error => self.require_languages(unknown),
            UnknownLanguages::Drop => {
                for &language in unknown {
                    self.warn(id, SweetWarning::UnknownLanguage { language });
                }
                Ok(())
            }
        }
    }

    pub(crate) fn xtea_decrypt(&self, data: &[u8]) -> SweetResult<String> {
        xtea_decrypt(self.game, data)
    }

    pub(crate) fn xtea_encrypt(&self, str: &str) -> SweetResult<Vec<u8>> {
        xtea_encrypt(self.game, str)
    }
}
