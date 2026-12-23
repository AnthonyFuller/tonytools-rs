use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::ser::PrettyFormatter;

use super::error::{EntryProblem, EntryProblemKind};
use super::raw::{RawFile, RawFileRef};
use crate::sweet::hashlist::{GameSet, HashKind};

/// A file for a given [`HashKind`] for a given set of games.
/// A `None` entry means the hash is known, but its name is not.
#[derive(Clone, Debug, PartialEq)]
pub struct HashListFile {
    games: GameSet,
    kind: HashKind,
    entries: BTreeMap<u32, Option<String>>,
}

/// What [`HashListFile::add_name`] did with a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddName {
    /// The hash was unnamed, and now has this name.
    Named,
    /// The hash already has this name.
    AlreadyNamed,
    /// The file doesn't have this hash, so the name was skipped (`find` adds hashes).
    NotInFile,
    /// The hash already has a different name (CRC32 collision). The existing name is kept.
    Collision { hash: u32, existing: String },
}

impl HashListFile {
    pub fn new(games: GameSet, kind: HashKind) -> Self {
        Self {
            games,
            kind,
            entries: BTreeMap::new(),
        }
    }

    /// [`from_json`](Self::from_json) for raw bytes.
    /// Text that isn't UTF-8 is a JSON error, with its position.
    pub fn from_slice(kind: HashKind, json: &[u8]) -> Result<Self, serde_json::Error> {
        let RawFile { games, entries } = serde_json::from_slice(json)?;
        Ok(Self {
            games,
            kind,
            entries,
        })
    }

    /// Parses the JSON. `_games` must be present and not empty. Every other
    /// key must be an 8-digit uppercase hex hash, and each may appear only once.
    ///
    /// Doesn't check names against hashes: [`problems`](Self::problems) does.
    pub fn from_json(kind: HashKind, json: &str) -> Result<Self, serde_json::Error> {
        Self::from_slice(kind, json.as_bytes())
    }

    /// `_games` first, then the entries sorted by hash, with a 4-space indent, uppercase hex and
    /// a trailing newline.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        let raw = RawFileRef {
            games: self.games,
            entries: &self.entries,
        };

        let mut out = Vec::new();
        let mut serializer =
            serde_json::Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(b"    "));
        raw.serialize(&mut serializer)?;
        out.push(b'\n');

        String::from_utf8(out).map_err(serde::ser::Error::custom)
    }

    pub fn games(&self) -> GameSet {
        self.games
    }

    pub fn kind(&self) -> HashKind {
        self.kind
    }

    /// Every hash in the file, in hash order, with its name if it's known.
    pub fn entries(&self) -> impl Iterator<Item = (u32, Option<&str>)> {
        self.entries
            .iter()
            .map(|(&hash, name)| (hash, name.as_deref()))
    }

    /// Whether the file has `hash`, named or not.
    pub fn contains(&self, hash: u32) -> bool {
        self.entries.contains_key(&hash)
    }

    /// `hash`'s name, if the file has it and it's named.
    pub fn name(&self, hash: u32) -> Option<&str> {
        self.entries.get(&hash).and_then(Option::as_deref)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many hashes have a name.
    pub fn named(&self) -> usize {
        self.entries.values().filter(|name| name.is_some()).count()
    }

    /// Names `name`'s hash if it's in the file and still unnamed.
    /// `name` is normalised first, so LINEs are upper-cased.
    pub fn add_name(&mut self, name: &str) -> AddName {
        let name = self.kind.normalise(name);
        let hash = self.kind.hash_name(&name);
        let Some(slot) = self.entries.get_mut(&hash) else {
            return AddName::NotInFile;
        };

        match slot {
            None => {
                *slot = Some(name.into_owned());
                AddName::Named
            }
            Some(existing) if existing.as_str() == name.as_ref() => AddName::AlreadyNamed,
            Some(existing) => AddName::Collision {
                hash,
                existing: existing.clone(),
            },
        }
    }

    /// Adds `hash` as unnamed. True if it was new.
    pub fn add_hash(&mut self, hash: u32) -> bool {
        match self.entries.entry(hash) {
            Entry::Vacant(entry) => {
                entry.insert(None);
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    /// Names that contain a NUL, LINEs that aren't upper-case, and names that don't hash to their
    /// key, in hash order. Each entry gets at most one problem, checked in that order.
    pub fn problems(&self) -> Vec<EntryProblem> {
        self.entries
            .iter()
            .filter_map(|(&hash, name)| {
                let name = name.as_deref()?;
                let kind = if name.contains('\0') {
                    EntryProblemKind::NulInName
                } else if self.kind.normalise(name) != name {
                    EntryProblemKind::LowercaseLine
                } else {
                    let actual = self.kind.hash_name(name);
                    if actual == hash {
                        return None;
                    }
                    EntryProblemKind::HashMismatch { actual }
                };

                Some(EntryProblem {
                    hash,
                    name: name.to_owned(),
                    kind,
                })
            })
            .collect()
    }
}
