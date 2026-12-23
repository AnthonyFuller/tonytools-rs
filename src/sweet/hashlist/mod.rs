use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Display;
use std::io::Cursor;
use std::sync::{Arc, LazyLock};

use bimap::BiMap;
use binrw::BinRead;
use glacier_commons::game::GlacierGame;
use serde::Serialize;
use thiserror::Error;

mod games;
mod raw;
pub mod repository;

pub use games::GameSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum HashKind {
    #[serde(rename = "soundtags")]
    Soundtag,
    #[serde(rename = "cases")]
    Switch,
    #[serde(rename = "lines")]
    Line,
}

impl HashKind {
    pub const ALL_KINDS: [Self; 3] = [Self::Soundtag, Self::Switch, Self::Line];

    /// `name` as it's hashed and stored. LINE names are always upper-cased, soundtags and
    /// switches are used as given.
    pub fn normalise(self, name: &str) -> Cow<'_, str> {
        match self {
            HashKind::Line => Cow::Owned(name.to_uppercase()),
            HashKind::Soundtag | HashKind::Switch => Cow::Borrowed(name),
        }
    }

    /// The hash of `name`: crc32 of its normalised form.
    pub fn hash_name(self, name: &str) -> u32 {
        crc32fast::hash(self.normalise(name).as_bytes())
    }

    /// `soundtags.json`, `cases.json`, or `lines.json`
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Soundtag => "soundtags.json",
            Self::Switch => "cases.json",
            Self::Line => "lines.json",
        }
    }

    pub fn from_file_name(name: &str) -> Option<Self> {
        match name {
            "soundtags.json" => Some(Self::Soundtag),
            "cases.json" => Some(Self::Switch),
            "lines.json" => Some(Self::Line),
            _ => None,
        }
    }
}

impl Display for HashKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(match self {
            Self::Soundtag => "soundtag",
            Self::Switch => "switch",
            Self::Line => "LINE",
        })
    }
}

/// `s` as a hash, if it's the 8-digit hex form [`GameView::name_or_hex`] writes.
pub fn parse_hex(s: &str) -> Option<u32> {
    (s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}

/// The hashes for one game (or set of games sharing a list).
#[derive(Clone, Default, PartialEq)]
struct GameHashes {
    tags: BiMap<u32, String>,
    switches: BiMap<u32, String>,
    lines: BiMap<u32, String>,
}

impl GameHashes {
    fn map(&self, kind: HashKind) -> &BiMap<u32, String> {
        match kind {
            HashKind::Soundtag => &self.tags,
            HashKind::Switch => &self.switches,
            HashKind::Line => &self.lines,
        }
    }

    fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.switches.is_empty() && self.lines.is_empty()
    }

    fn map_mut(&mut self, kind: HashKind) -> &mut BiMap<u32, String> {
        match kind {
            HashKind::Soundtag => &mut self.tags,
            HashKind::Switch => &mut self.switches,
            HashKind::Line => &mut self.lines,
        }
    }

    /// Adds `other`'s entries. When a hash or name is already present, the existing entry wins.
    fn merge_from(&mut self, other: &GameHashes) {
        for kind in HashKind::ALL_KINDS {
            let map = self.map_mut(kind);
            for (&hash, name) in other.map(kind) {
                let _ = map.insert_no_overwrite(hash, name.clone());
            }
        }
    }
}

static EMPTY: LazyLock<GameHashes> = LazyLock::new(GameHashes::default);

/// Names for the hashes in language resources, per game.
#[derive(Clone, Default)]
pub struct SweetHashList {
    /// The hash list version, or `None` if none is loaded.
    pub version: Option<u32>,
    /// Hashes loaded from the hash list on file.
    loaded: HashMap<GlacierGame, Arc<GameHashes>>,
    /// Hashes added at runtime, one block per game.
    custom: HashMap<GlacierGame, GameHashes>,
}

#[derive(Debug, Error)]
pub enum HashListError {
    #[error("invalid hash list file (expected an HMLA or G2SW header)")]
    InvalidFile,

    #[error("trailing data after the hash list body")]
    TrailingData,

    #[error("checksum mismatch - the hash list is corrupt or incomplete")]
    InvalidChecksum,

    #[error("two blocks claim the same game")]
    OverlappingGames,

    /// Two WOA games disagree on an entry, and legacy HMLA lists can only hold one of them.
    #[error(
        "WOA games disagree on a {kind}: {first_hash:08X} is {first_name:?} in {first_game}, \
        {second_hash:08X} is {second_name:?} in {second_game}"
    )]
    LegacyConflict {
        kind: HashKind,
        first_game: GlacierGame,
        first_hash: u32,
        first_name: String,
        second_game: GlacierGame,
        second_hash: u32,
        second_name: String,
    },

    #[error("LINE names must be upper-case: {0:?}")]
    LowercaseLine(String),

    #[error("a name contains a NUL character, which a hash list can't store: {0:?}")]
    NulInName(String),

    #[error("malformed hash list data")]
    Binary(#[from] binrw::Error),

    #[error("the hash list has no version to package with")]
    NoVersion,
}

fn read_header(cursor: &mut Cursor<&[u8]>) -> Result<raw::Header, HashListError> {
    let header = raw::Header::read(cursor)?;
    if !matches!(&header.magic, b"HMLA" | b"G2SW") {
        return Err(HashListError::InvalidFile);
    }

    Ok(header)
}

impl SweetHashList {
    /// The version in a hash list's header, without loading the rest or checking the checksum.
    pub fn read_version(data: &[u8]) -> Result<u32, HashListError> {
        Ok(read_header(&mut Cursor::new(data))?.version)
    }

    /// Loads an HMLA or G2SW hash list.
    /// - HMLA list applies to H2016, H2, and H3.
    /// - For G2SW lists, flags for games this version doesn't know are ignored, allowing newer lists to be loaded.
    pub fn load(data: &[u8]) -> Result<Self, HashListError> {
        let mut cursor = Cursor::new(data);
        let header = read_header(&mut cursor)?;

        if header.checksum != crc32fast::hash(&data[cursor.position() as usize..]) {
            return Err(HashListError::InvalidChecksum);
        }

        // An HMLA list is one unflagged body for WOA; a G2SW list flags each of its bodies.
        let blocks = match &header.magic {
            b"HMLA" => vec![(GameSet::WOA, raw::Body::read(&mut cursor)?)],
            _ => raw::MultiBody::read(&mut cursor)?
                .contents
                .into_iter()
                .map(|block| (GameSet::from_bits_truncate(block.flags), block.body))
                .collect(),
        };

        if cursor.position() as usize != data.len() {
            return Err(HashListError::TrailingData);
        }

        // Each block is stored once; every game it's flagged for shares it.
        let mut loaded = HashMap::new();
        for (games, body) in blocks {
            let hashes = Arc::new(GameHashes::try_from(body)?);
            for game in games.iter() {
                if loaded.insert(game, hashes.clone()).is_some() {
                    return Err(HashListError::OverlappingGames);
                }
            }
        }

        Ok(SweetHashList {
            version: Some(header.version),
            loaded,
            custom: HashMap::new(),
        })
    }

    /// Moves the custom entries into the loaded ones, so they're kept by
    /// [`package`](Self::package) and [`package_legacy`](Self::package_legacy).
    /// When they disagree, loaded wins, as it does when names are looked up.
    pub fn promote_custom(&mut self) {
        for (game, custom) in std::mem::take(&mut self.custom) {
            if custom.is_empty() {
                continue;
            }

            Arc::make_mut(self.loaded.entry(game).or_default()).merge_from(&custom);
        }
    }

    /// Add a custom entry for `game`. Returns false, and changes nothing, if the hash (or name)
    /// is already known for that game (whether that be from the loaded list or an earlier add).
    ///
    /// LINE names are stored upper-cased (see [`HashKind::normalise`]), so a LINE `name` with
    /// lowercase letters is a [`HashListError::LowercaseLine`] error: it could never be found by
    /// name. [`add_name`](Self::add_name) upper-cases it for you.
    pub fn add(
        &mut self,
        game: GlacierGame,
        kind: HashKind,
        hash: u32,
        name: &str,
    ) -> Result<bool, HashListError> {
        if kind.normalise(name) != name {
            return Err(HashListError::LowercaseLine(name.to_owned()));
        }
        Ok(self.insert(game, kind, hash, name))
    }

    /// Packages the list as a G2SW hash list with its [`version`](Self::version),
    /// using only loaded entries. Games with identical hashes share one block,
    /// e.g. H2016, H2 and H3 when their hashes came from an HMLA list.
    /// Games with no hashes are left out.
    ///
    /// Custom entries are left out, call [`promote_custom`](Self::promote_custom) first to include them.
    ///
    /// Entries are sorted by hash, so the same list always packages to the same bytes.
    pub fn package(&self) -> Result<Vec<u8>, HashListError> {
        let version = self.version.ok_or(HashListError::NoVersion)?;

        let mut blocks: Vec<(GameSet, GameHashes)> = Vec::new();
        for &game in GlacierGame::ALL_GAMES {
            let hashes = self.loaded(game).clone();
            if hashes.is_empty() {
                continue;
            }

            let flag = GameSet::single(game);
            match blocks.iter_mut().find(|(_, block)| *block == hashes) {
                Some((flags, _)) => *flags |= flag,
                None => blocks.push((flag, hashes)),
            }
        }

        let mut body = Vec::new();
        body.extend((blocks.len() as u32).to_le_bytes());
        for (flags, hashes) in &blocks {
            body.extend(flags.bits().to_le_bytes());
            raw::write_body(&mut body, hashes)?;
        }

        Ok(raw::with_header(b"G2SW", version, body))
    }

    /// Like [`package`](Self::package), but writes a legacy HMLA hash list.
    ///
    /// HMLA has one body covering all of WOA, so only the loaded hashes of H2016, H2, and H3
    /// are merged into it. If two of them disagree on an entry, a [`LegacyConflict`](HashListError::LegacyConflict)
    /// error will be raised. Other games are ignored.
    pub fn package_legacy(&self) -> Result<Vec<u8>, HashListError> {
        let version = self.version.ok_or(HashListError::NoVersion)?;

        let mut merged = GameHashes::default();
        let mut seen: Vec<&Arc<GameHashes>> = Vec::new();

        for game in GameSet::WOA.iter() {
            let Some(hashes) = self.loaded.get(&game) else {
                continue; // nothing loaded for this game
            };

            if seen.iter().any(|&s| Arc::ptr_eq(s, hashes)) {
                continue; // the same block a game already merged
            }
            seen.push(hashes);

            for kind in HashKind::ALL_KINDS {
                let map = merged.map_mut(kind);
                for (&hash, name) in hashes.map(kind) {
                    match (map.get_by_left(&hash), map.get_by_right(name)) {
                        // The hash already has a different name.
                        (Some(existing), _) if existing != name => {
                            return Err(HashListError::LegacyConflict {
                                kind,
                                first_game: self.legacy_origin(kind, hash, existing),
                                first_hash: hash,
                                first_name: existing.clone(),
                                second_game: game,
                                second_hash: hash,
                                second_name: name.clone(),
                            });
                        }
                        // The name already has a different hash.
                        (_, Some(&existing)) if existing != hash => {
                            return Err(HashListError::LegacyConflict {
                                kind,
                                first_game: self.legacy_origin(kind, existing, name),
                                first_hash: existing,
                                first_name: name.clone(),
                                second_game: game,
                                second_hash: hash,
                                second_name: name.clone(),
                            });
                        }
                        // The same entry is already there.
                        (Some(_), _) => {}
                        _ => {
                            map.insert(hash, name.clone());
                        }
                    }
                }
            }
        }

        let mut body = Vec::new();
        raw::write_body(&mut body, &merged)?;
        Ok(raw::with_header(b"HMLA", version, body))
    }

    /// Same as [`add`](Self::add), but with hash = crc32(name). LINE names are upper-cased
    /// first, so this can't fail.
    pub fn add_name(&mut self, game: GlacierGame, kind: HashKind, name: &str) -> bool {
        let name = kind.normalise(name);
        self.insert(game, kind, kind.hash_name(&name), &name)
    }

    /// The hashes for `game`, or an empty set if this list has none for it.
    pub fn for_game(&self, game: GlacierGame) -> GameView<'_> {
        GameView {
            loaded: self.loaded(game),
            custom: self.custom.get(&game).unwrap_or(&EMPTY),
        }
    }

    /// Drops the loaded list, keeping custom entries.
    pub fn clear(&mut self) {
        self.version = None;
        self.loaded.clear();
    }

    /// Drops the custom list, keeping loaded entries.
    pub fn clear_custom(&mut self) {
        self.custom.clear();
    }

    /// Resets this [`SweetHashList`]` to its default values.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// This list with `other`'s custom entries instead of its own: e.g. to keep names added at
    /// runtime when a newer list replaces `other`.
    pub fn with_custom_from(self, other: &SweetHashList) -> Self {
        Self {
            custom: other.custom.clone(),
            ..self
        }
    }

    // Internal helpers

    /// A list whose `loaded` hashes are `games`, with no custom entries.
    fn from_loaded(
        version: Option<u32>,
        games: impl IntoIterator<Item = (GlacierGame, GameHashes)>,
    ) -> Self {
        Self {
            version,
            loaded: games
                .into_iter()
                .map(|(game, hashes)| (game, Arc::new(hashes)))
                .collect(),
            custom: HashMap::new(),
        }
    }

    /// Adds an entry whose name is already normalised. False if it's already known.
    fn insert(&mut self, game: GlacierGame, kind: HashKind, hash: u32, name: &str) -> bool {
        if self.for_game(game).known(kind, hash, name) {
            return false;
        }

        self.custom
            .entry(game)
            .or_default()
            .map_mut(kind)
            .insert(hash, name.to_owned());
        true
    }

    fn loaded(&self, game: GlacierGame) -> &GameHashes {
        self.loaded.get(&game).map(Arc::as_ref).unwrap_or(&EMPTY)
    }

    /// The first WOA game whose loaded hashes have `hash` named `name`.
    /// Returns the game the merged entry came from, as the merge goes in WOA order.
    fn legacy_origin(&self, kind: HashKind, hash: u32, name: &str) -> GlacierGame {
        GameSet::WOA
            .iter()
            .find(|&game| {
                self.loaded(game)
                    .map(kind)
                    .get_by_left(&hash)
                    .is_some_and(|n| n == name)
            })
            .expect("a merged entry comes from a WOA game")
    }
}

/// The hashes for a particular game, split into loaded and custom.
#[derive(Clone, Copy)]
pub struct GameView<'a> {
    loaded: &'a GameHashes,
    custom: &'a GameHashes,
}

impl<'a> GameView<'a> {
    /// Whether the hash or the name is already known (loaded or custom).
    fn known(&self, kind: HashKind, hash: u32, name: &str) -> bool {
        self.name(kind, hash).is_some() || self.hash(kind, name).is_some()
    }

    pub fn name(&self, kind: HashKind, hash: u32) -> Option<&'a str> {
        self.loaded
            .map(kind)
            .get_by_left(&hash)
            .or_else(|| self.custom.map(kind).get_by_left(&hash))
            .map(String::as_str)
    }

    pub fn hash(&self, kind: HashKind, name: &str) -> Option<u32> {
        let name = kind.normalise(name);
        self.loaded
            .map(kind)
            .get_by_right(name.as_ref())
            .or_else(|| self.custom.map(kind).get_by_right(name.as_ref()))
            .copied()
    }

    /// The known name, or the hash as 8-digit hex.
    pub fn name_or_hex(&self, kind: HashKind, hash: u32) -> String {
        self.name(kind, hash)
            .map_or_else(|| format!("{hash:08X}"), str::to_owned)
    }

    /// The known hash, else `name` parsed as hex, else crc32(name).
    ///
    /// Known names must come first: see [`SweetHashList`] for why the list has to match.
    pub fn resolve(&self, kind: HashKind, name: &str) -> u32 {
        self.hash(kind, name)
            .or_else(|| parse_hex(name))
            .unwrap_or_else(|| kind.hash_name(name))
    }
}
