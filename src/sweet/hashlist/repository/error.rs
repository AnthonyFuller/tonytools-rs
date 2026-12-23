use std::{fmt, path::PathBuf};

use glacier_commons::game::GlacierGame;
use thiserror::Error;

use crate::sweet::{
    game_name,
    hashlist::{GameSet, HashKind},
};

#[derive(Clone, Debug, PartialEq)]
pub enum EntryProblemKind {
    HashMismatch { actual: u32 },
    LowercaseLine,
    NulInName,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntryProblem {
    pub hash: u32,
    pub name: String,
    pub kind: EntryProblemKind,
}

impl fmt::Display for EntryProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X} {:?}: ", self.hash, self.name)?;
        match self.kind {
            EntryProblemKind::HashMismatch { actual } => {
                write!(f, "the name hashes to {actual:08X}")
            }
            EntryProblemKind::LowercaseLine => f.write_str("LINE names must be upper-case"),
            EntryProblemKind::NulInName => f.write_str("names can't contain a NUL character"),
        }
    }
}

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("couldn't read or write {path:?}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("couldn't write {path:?} as JSON")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("no {kind} file for {}", game_name(*.game))]
    NoFile { game: GlacierGame, kind: HashKind },

    /// Everything wrong with the repository, all at once.
    #[error("the hash list repository has {} problem(s)", .0.len())]
    Invalid(Vec<RepositoryProblem>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RepositoryProblem {
    /// The file isn't a valid repository file.
    /// `error` is serde_json's message, with its line and column.
    Malformed { path: PathBuf, error: String },

    /// Two files of the same kind both claim `games`.
    Overlap {
        first: PathBuf,
        second: PathBuf,
        kind: HashKind,
        games: GameSet,
    },

    Entry {
        path: PathBuf,
        problem: EntryProblem,
    },

    /// The file's name says one kind, but it holds another.
    WrongFileName { path: PathBuf, kind: HashKind },
}

impl fmt::Display for RepositoryProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Overlap {
                first,
                second,
                kind,
                games,
            } => write!(
                f,
                "{} and {} both hold {kind} hashes for {games}",
                first.display(),
                second.display(),
            ),
            Self::Entry { path, problem } => write!(f, "{}: {problem}", path.display()),
            Self::WrongFileName { path, kind } => write!(
                f,
                "{}: holds {kind} hashes, so it should be named {}",
                path.display(),
                kind.file_name(),
            ),
        }
    }
}
