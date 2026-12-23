use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::de::{self, Deserializer, MapAccess, Unexpected, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};

use crate::sweet::hashlist::GameSet;

/// The key holding a file's games.
const GAMES_KEY: &str = "_games";

/// A hash as the repo writes it: exactly 8 uppercase hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct HexHash(pub u32);

impl fmt::Display for HexHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

impl FromStr for HexHash {
    type Err = ();

    /// Only accepts the repo's own form. Lowercase, other lengths, or a `0x` prefix are rejected.
    fn from_str(s: &str) -> Result<Self, ()> {
        if s.len() != 8 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')) {
            return Err(());
        }
        u32::from_str_radix(s, 16).map(Self).map_err(|_| ())
    }
}

impl Serialize for HexHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A key in a repo file: `_games`, or a hash.
enum Key {
    Games,
    Hash(u32),
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;

        impl Visitor<'_> for KeyVisitor {
            type Value = Key;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("`_games` or an 8-digit uppercase hex hash")
            }

            fn visit_str<E: de::Error>(self, s: &str) -> Result<Key, E> {
                if s == GAMES_KEY {
                    return Ok(Key::Games);
                }
                s.parse::<HexHash>()
                    .map(|hash| Key::Hash(hash.0))
                    .map_err(|()| E::invalid_value(Unexpected::Str(s), &self))
            }
        }

        deserializer.deserialize_str(KeyVisitor)
    }
}

/// A repo file as read from JSON.
///
/// Stricter than a derived map: a repeated hash or `_games` is an error rather than the last one
/// winning, and `_games` must be present and list at least one game.
pub(super) struct RawFile {
    pub games: GameSet,
    pub entries: BTreeMap<u32, Option<String>>,
}

impl<'de> Deserialize<'de> for RawFile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RawFileVisitor;

        impl<'de> Visitor<'de> for RawFileVisitor {
            type Value = RawFile;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a hash list file: `_games` and 8-digit uppercase hex hashes")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawFile, A::Error> {
                let mut games = None;
                let mut entries = BTreeMap::new();

                while let Some(key) = map.next_key::<Key>()? {
                    match key {
                        Key::Games => {
                            if games.is_some() {
                                return Err(de::Error::duplicate_field(GAMES_KEY));
                            }
                            games = Some(map.next_value::<GameSet>()?);
                        }
                        Key::Hash(hash) => {
                            let name = map.next_value::<Option<String>>()?;
                            if entries.insert(hash, name).is_some() {
                                return Err(de::Error::custom(format_args!(
                                    "duplicate hash {}",
                                    HexHash(hash)
                                )));
                            }
                        }
                    }
                }

                let games = games.ok_or_else(|| de::Error::missing_field(GAMES_KEY))?;
                if games.is_empty() {
                    return Err(de::Error::custom("`_games` must list at least one game"));
                }

                Ok(RawFile { games, entries })
            }
        }

        deserializer.deserialize_map(RawFileVisitor)
    }
}

/// A repo file to write: `_games` first, then the entries in hash order.
pub(super) struct RawFileRef<'a> {
    pub games: GameSet,
    pub entries: &'a BTreeMap<u32, Option<String>>,
}

impl Serialize for RawFileRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.entries.len() + 1))?;
        map.serialize_entry(GAMES_KEY, &self.games)?;
        for (&hash, name) in self.entries {
            map.serialize_entry(&HexHash(hash), name)?;
        }
        map.end()
    }
}
