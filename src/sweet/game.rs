use glacier_commons::game::GlacierGame;
use thiserror::Error;

#[derive(Debug, Error)]
#[error("unknown game {0:?} (expected H1, H2, H3 or KNT, or an alias)")]
pub struct UnknownGame(pub String);

/// Every name [`parse_game`] accepts. Each game's canonical name ([`game_name`]) is first.
const ALIASES: &[(&str, GlacierGame)] = &[
    ("H1", GlacierGame::H1),
    ("H2016", GlacierGame::H1),
    ("HM2016", GlacierGame::H1),
    ("H2", GlacierGame::H2),
    ("HM2", GlacierGame::H2),
    ("H3", GlacierGame::H3),
    ("HM3", GlacierGame::H3),
    ("KNT", GlacierGame::FL),
    ("FL", GlacierGame::FL),
    ("007", GlacierGame::FL),
];

/// Parses a game name, ignoring case. Accepts:
/// - H1: `H1`, `H2016`, `HM2016`
/// - H2: `H2`, `HM2`
/// - H3: `H3`, `HM3`
/// - FL: `KNT`, `FL`, `007`
pub fn parse_game(s: &str) -> Result<GlacierGame, UnknownGame> {
    ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(s))
        .map(|&(_, game)| game)
        .ok_or_else(|| UnknownGame(s.to_owned()))
}

/// The canonical short name, the one [`parse_game`] reads back: `H1`, `H2`, `H3` or `KNT`.
pub const fn game_name(game: GlacierGame) -> &'static str {
    match game {
        GlacierGame::H1 => "H1",
        GlacierGame::H2 => "H2",
        GlacierGame::H3 => "H3",
        GlacierGame::FL => "KNT",
    }
}
