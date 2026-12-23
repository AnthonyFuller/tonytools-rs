use glacier_commons::{
    game::GlacierGame,
    metadata::{LanguageCode, ResourceMetadata},
};
use wasm_bindgen::prelude::*;

use crate::sweet::{
    clng::CascadingLanguageDependencies,
    ditl::DialogSoundTemplateList,
    dlge::SweetDialogEvent,
    hashlist::{HashKind, SweetHashList},
    locr::LocalizedTextResource,
    report,
    rtlv::RuntimeLocalizedVideo,
    SweetContext, SweetOptions, SweetResource, UnknownLanguages,
};

#[wasm_bindgen(start)]
pub fn main() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
#[derive(Clone, Copy)]
pub enum Game {
    H2016,
    H2,
    H3,
    KNT,
}

impl From<Game> for GlacierGame {
    fn from(game: Game) -> Self {
        match game {
            Game::H2016 => GlacierGame::H1,
            Game::H2 => GlacierGame::H2,
            Game::H3 => GlacierGame::H3,
            Game::KNT => GlacierGame::FL,
        }
    }
}

#[wasm_bindgen]
#[derive(Clone, Copy)]
pub enum FileType {
    CLNG,
    DITL,
    DLGE,
    LOCR,
    RTLV,
}

#[wasm_bindgen]
#[derive(Clone, Copy)]
pub enum HashType {
    Soundtag,
    Switch,
    Line,
}

impl From<HashType> for HashKind {
    fn from(kind: HashType) -> Self {
        match kind {
            HashType::Soundtag => HashKind::Soundtag,
            HashType::Switch => HashKind::Switch,
            HashType::Line => HashKind::Line,
        }
    }
}

/// The hash of `name`. A crc32 of the name, with LINE names upper-cased first.
#[wasm_bindgen(js_name = hashName)]
pub fn hash_name(kind: HashType, name: &str) -> u32 {
    HashKind::from(kind).hash_name(name)
}

/// A loaded hash list, plus any custom entries added to it.
#[wasm_bindgen]
pub struct HashList(SweetHashList);

#[wasm_bindgen]
impl HashList {
    /// An empty hash list. Every hash will convert to hex.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self(SweetHashList::default())
    }

    /// Loads a hash list file.
    pub fn load(data: &[u8]) -> Result<HashList, JsError> {
        SweetHashList::load(data).map(Self).map_err(js_error)
    }

    /// The loaded list's version, or `undefined` if none is loaded.
    #[wasm_bindgen(getter)]
    pub fn version(&self) -> Option<u32> {
        self.0.version
    }

    /// The version in a hash list file's header, without loading the rest.
    #[wasm_bindgen(js_name = readVersion)]
    pub fn read_version(data: &[u8]) -> Result<u32, JsError> {
        SweetHashList::read_version(data).map_err(js_error)
    }

    /// Adds a custom entry. Returns false if the list already has the hash or name.
    /// Throws if a LINE name isn't upper-case.
    pub fn add(
        &mut self,
        game: Game,
        kind: HashType,
        hash: u32,
        name: &str,
    ) -> Result<bool, JsError> {
        self.0
            .add(game.into(), kind.into(), hash, name)
            .map_err(js_error)
    }

    /// Adds a custom entry, hashing `name` (LINE names are upper-cased first).
    /// Returns false if the hash or name was already known, loaded or custom.
    #[wasm_bindgen(js_name = addName)]
    pub fn add_name(&mut self, game: Game, kind: HashType, name: &str) -> bool {
        self.0.add_name(game.into(), kind.into(), name)
    }

    /// Drops the loaded list, keeping custom entries.
    pub fn clear(&mut self) {
        self.0.clear()
    }

    /// Removes all custom entries.
    #[wasm_bindgen(js_name = clearCustom)]
    pub fn clear_custom(&mut self) {
        self.0.clear_custom()
    }

    /// Drops the loaded list and every custom entry.
    pub fn reset(&mut self) {
        self.0.reset()
    }

    /// Replaces the loaded list with the one in `data`, keeping custom entries.
    /// On error, nothing changes.
    pub fn replace(&mut self, data: &[u8]) -> Result<(), JsError> {
        let loaded = SweetHashList::load(data).map_err(js_error)?;
        self.0 = loaded.with_custom_from(&self.0);
        Ok(())
    }

    /// The name of `hash` for `game`, loaded or custom, or `undefined` if it's unknown.
    pub fn name(&self, game: Game, kind: HashType, hash: u32) -> Option<String> {
        self.0
            .for_game(game.into())
            .name(kind.into(), hash)
            .map(str::to_owned)
    }

    /// The hash of `name` for `game`, if it's a known name (loaded or custom).
    /// LINE names are matched ignoring case.
    pub fn hash(&self, game: Game, kind: HashType, name: &str) -> Option<u32> {
        self.0.for_game(game.into()).hash(kind.into(), name)
    }
}

impl Default for HashList {
    fn default() -> Self {
        Self::new()
    }
}

/// A rebuilt resource and its metadata (as JSON).
#[wasm_bindgen(getter_with_clone)]
pub struct Rebuilt {
    pub file: Vec<u8>,
    pub meta: String,
}

/// A snapshot of `game`'s retail languages. Only a fallback! Prefer reading them from the game.
#[wasm_bindgen(js_name = retailLanguages)]
pub fn retail_languages(game: Game) -> Vec<String> {
    crate::sweet::retail_languages(game.into())
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// Converts a resource to JSON. `languages` are the game's languages, in order.
#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub fn convert(
    file_type: FileType,
    data: &[u8],
    meta_json: &str,
    game: Game,
    languages: Vec<String>,
    hash_list: &HashList,
    hex_precision: Option<bool>,
) -> Result<String, JsError> {
    let languages = parse_languages(&languages)?;
    let options = SweetOptions {
        hex_precision: hex_precision.unwrap_or(false),
        ..Default::default()
    };
    let cx = context(hash_list, game, &languages, options);
    let metadata: ResourceMetadata = serde_json::from_str(meta_json).map_err(js_error)?;

    match file_type {
        FileType::CLNG => convert_as::<CascadingLanguageDependencies>(&cx, data, &metadata),
        FileType::DITL => convert_as::<DialogSoundTemplateList>(&cx, data, &metadata),
        FileType::DLGE => convert_as::<SweetDialogEvent>(&cx, data, &metadata),
        FileType::LOCR => convert_as::<LocalizedTextResource>(&cx, data, &metadata),
        FileType::RTLV => convert_as::<RuntimeLocalizedVideo>(&cx, data, &metadata),
    }
}

/// Rebuilds a resource from its JSON. `languages` are the game's languages, in order.
/// `drop_unknown_languages` leaves out languages not in that list (with a warning) instead of
/// failing, e.g. when porting from another game.
#[wasm_bindgen]
pub fn rebuild(
    file_type: FileType,
    json: &str,
    game: Game,
    languages: Vec<String>,
    hash_list: &HashList,
    symmetric: Option<bool>,
    drop_unknown_languages: Option<bool>,
) -> Result<Rebuilt, JsError> {
    let languages = parse_languages(&languages)?;
    let options = SweetOptions {
        symmetric: symmetric.unwrap_or(false),
        unknown_languages: match drop_unknown_languages.unwrap_or(false) {
            true => UnknownLanguages::Drop,
            false => UnknownLanguages::Error,
        },
        ..Default::default()
    };
    let cx = context(hash_list, game, &languages, options);

    match file_type {
        FileType::CLNG => rebuild_as::<CascadingLanguageDependencies>(&cx, json),
        FileType::DITL => rebuild_as::<DialogSoundTemplateList>(&cx, json),
        FileType::DLGE => rebuild_as::<SweetDialogEvent>(&cx, json),
        FileType::LOCR => rebuild_as::<LocalizedTextResource>(&cx, json),
        FileType::RTLV => rebuild_as::<RuntimeLocalizedVideo>(&cx, json),
    }
}

fn convert_as<T: SweetResource>(
    cx: &SweetContext,
    data: &[u8],
    metadata: &ResourceMetadata,
) -> Result<String, JsError> {
    let resource: T = cx.convert(data, metadata).map_err(js_error)?;
    serde_json::to_string(&resource).map_err(js_error)
}

fn rebuild_as<T: SweetResource>(cx: &SweetContext, json: &str) -> Result<Rebuilt, JsError> {
    let resource = T::from_json(cx, json).map_err(js_error)?;
    let rebuilt = cx.rebuild(&resource).map_err(js_error)?;
    Ok(Rebuilt {
        file: rebuilt.file,
        meta: serde_json::to_string(&rebuilt.meta).map_err(js_error)?,
    })
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = warn)]
    fn console_warn(message: &str);
}

fn context<'a>(
    hash_list: &'a HashList,
    game: Game,
    languages: &'a [LanguageCode],
    options: SweetOptions,
) -> SweetContext<'a> {
    SweetContext::new(&hash_list.0, game.into(), languages)
        .with_options(options)
        .with_warnings(&|id, w| console_warn(&format!("{id}: {w}")))
}

fn parse_languages(languages: &[String]) -> Result<Vec<LanguageCode>, JsError> {
    languages
        .iter()
        .map(|l| LanguageCode::try_from(l.as_str()).map_err(js_error))
        .collect()
}

/// A JS `Error` carrying the whole error chain.
fn js_error(err: impl std::error::Error + 'static) -> JsError {
    JsError::new(&report(&err))
}
