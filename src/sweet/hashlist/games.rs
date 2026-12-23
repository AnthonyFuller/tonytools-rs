use std::fmt::{self, Debug};
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

use glacier_commons::game::GlacierGame;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

use crate::sweet::{game_name, parse_game};

/// The bit a game is flagged with in a G2SW block.
const fn flag(game: GlacierGame) -> u32 {
    match game {
        GlacierGame::H1 => 1 << 0,
        GlacierGame::H2 => 1 << 1,
        GlacierGame::H3 => 1 << 2,
        GlacierGame::FL => 1 << 3,
    }
}

/// Every known game's flag.
const ALL: u32 =
    flag(GlacierGame::H1) | flag(GlacierGame::H2) | flag(GlacierGame::H3) | flag(GlacierGame::FL);

/// A set of games, stored as G2SW block flags.
///
/// Serialises as a list of [`game_name`]s. Deserialising fails on an unknown game.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct GameSet(u32);

impl GameSet {
    pub const EMPTY: Self = Self(0);

    /// The games an HMLA list covers.
    pub const WOA: Self =
        Self(flag(GlacierGame::H1) | flag(GlacierGame::H2) | flag(GlacierGame::H3));

    /// The set holding only `game`.
    pub const fn single(game: GlacierGame) -> Self {
        Self(flag(game))
    }

    /// The set's G2SW flags.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// The set from G2SW flags, ignoring bits that aren't a known game.
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & ALL)
    }

    pub const fn contains(self, game: GlacierGame) -> bool {
        self.0 & flag(game) != 0
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn insert(&mut self, game: GlacierGame) {
        self.0 |= flag(game);
    }

    /// The games in the set, in `GlacierGame::ALL_GAMES` order.
    pub fn iter(self) -> impl Iterator<Item = GlacierGame> {
        GlacierGame::ALL_GAMES
            .iter()
            .copied()
            .filter(move |&game| self.contains(game))
    }
}

impl From<GlacierGame> for GameSet {
    fn from(game: GlacierGame) -> Self {
        Self::single(game)
    }
}

impl FromIterator<GlacierGame> for GameSet {
    fn from_iter<I: IntoIterator<Item = GlacierGame>>(games: I) -> Self {
        let mut set = Self::EMPTY;
        for game in games {
            set.insert(game);
        }
        set
    }
}

impl BitAnd for GameSet {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for GameSet {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

impl BitOr for GameSet {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for GameSet {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl Debug for GameSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GameSet")?;
        f.debug_set().entries(self.iter()).finish()
    }
}

impl Serialize for GameSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter().map(game_name))
    }
}

impl<'de> Deserialize<'de> for GameSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|name| parse_game(name))
            .collect::<Result<_, _>>()
            .map_err(de::Error::custom)
    }
}

impl fmt::Display for GameSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, game) in self.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            f.write_str(game_name(game))?;
        }
        Ok(())
    }
}
