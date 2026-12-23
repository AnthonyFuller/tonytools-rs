mod error;
mod file;
mod raw;

use std::{
    collections::{BTreeSet, HashMap},
    fmt, fs,
    path::{Path, PathBuf},
};

use glacier_commons::game::GlacierGame;
use serde::Serialize;

use super::{GameHashes, GameSet, HashKind, SweetHashList};

pub use error::{EntryProblem, EntryProblemKind, RepositoryError, RepositoryProblem};
pub use file::{AddName, HashListFile};

/// A file in a repository, paired with where it's saved.
#[derive(Clone, Debug)]
pub struct RepositoryFile {
    pub path: PathBuf,
    pub file: HashListFile,
}

/// A hash list repository: every `soundtags.json`, `cases.json` and `lines.json` in a folder,
/// with exactly one file per (game, kind).
#[derive(Clone, Debug)]
pub struct HashListRepository {
    /// Sorted by path, so problems and stats always come out in the same order.
    files: Vec<RepositoryFile>,
    /// The indices of files that changed since they were loaded.
    /// These are the only files `save` writes (along with files not on disk).
    changed: BTreeSet<usize>,
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> RepositoryError + '_ {
    move |source| RepositoryError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Whether `a` and `b` are the same apart from carriage returns. serde_json escapes `\r` inside
/// strings, so a raw one in a repository file can only be a line ending.
fn same_ignoring_cr(a: &[u8], b: &[u8]) -> bool {
    fn strip(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
        bytes.iter().copied().filter(|&b| b != b'\r')
    }
    strip(a).eq(strip(b))
}

impl HashListRepository {
    /// Loads every repository file under `dir`, skipping folders that start with `.`, then
    /// checks it as [`from_files`](Self::from_files) does. A file that can't be read is an
    /// [`Io`](RepositoryError::Io) error at once. Malformed JSON is collected with the other problems.
    pub fn open(dir: &Path) -> Result<Self, RepositoryError> {
        let mut files = Vec::new();
        let mut malformed = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];

        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).map_err(io_error(&dir))? {
                let entry = entry.map_err(io_error(&dir))?;
                let path = entry.path();
                let file_type = entry.file_type().map_err(io_error(&path))?;

                // A name that isn't UTF-8 can't be a repository file or a folder we'd skip.
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };

                if file_type.is_dir() {
                    if !name.starts_with('.') {
                        dirs.push(path);
                    }
                    continue;
                }

                let Some(kind) = HashKind::from_file_name(name) else {
                    continue;
                };

                let json = fs::read(&path).map_err(io_error(&path))?;
                match HashListFile::from_slice(kind, &json) {
                    Ok(file) => files.push(RepositoryFile { path, file }),
                    Err(error) => malformed.push((path, error.to_string())),
                }
            }
        }

        // Files that didn't parse cannot be checked for overlaps, so they are reported on their own.
        if !malformed.is_empty() {
            malformed.sort_by(|a, b| a.0.cmp(&b.0));
            return Err(RepositoryError::Invalid(
                malformed
                    .into_iter()
                    .map(|(path, error)| RepositoryProblem::Malformed { path, error })
                    .collect(),
            ));
        }

        Self::from_files(files)
    }

    /// Checks that each file's name matches its kind, that no two files of a kind share a game,
    /// and that no file has [`problems`](HashListFile::problems).
    /// Every failure is reported at once, as [`Invalid`](RepositoryError::Invalid).
    pub fn from_files(mut files: Vec<RepositoryFile>) -> Result<Self, RepositoryError> {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let mut problems = Vec::new();

        for rf in &files {
            let named = rf
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(HashKind::from_file_name);

            if named != Some(rf.file.kind()) {
                problems.push(RepositoryProblem::WrongFileName {
                    path: rf.path.clone(),
                    kind: rf.file.kind(),
                });
            }
        }

        for (i, first) in files.iter().enumerate() {
            for second in &files[i + 1..] {
                let games = first.file.games() & second.file.games();
                if first.file.kind() == second.file.kind() && !games.is_empty() {
                    problems.push(RepositoryProblem::Overlap {
                        first: first.path.clone(),
                        second: second.path.clone(),
                        kind: first.file.kind(),
                        games,
                    });
                }
            }
        }

        for rf in &files {
            problems.extend(rf.file.problems().into_iter().map(|problem| {
                RepositoryProblem::Entry {
                    path: rf.path.clone(),
                    problem,
                }
            }));
        }

        if problems.is_empty() {
            Ok(Self {
                files,
                changed: BTreeSet::new(),
            })
        } else {
            Err(RepositoryError::Invalid(problems))
        }
    }

    pub fn files(&self) -> &[RepositoryFile] {
        &self.files
    }

    /// The index of the file holding `game`'s `kind` hashes.
    fn position(&self, game: GlacierGame, kind: HashKind) -> Result<usize, RepositoryError> {
        self.files
            .iter()
            .position(|f| f.file.kind() == kind && f.file.games().contains(game))
            .ok_or(RepositoryError::NoFile { game, kind })
    }

    /// The file holding `game`'s `kind` hashes.
    pub fn file(
        &self,
        game: GlacierGame,
        kind: HashKind,
    ) -> Result<&RepositoryFile, RepositoryError> {
        Ok(&self.files[self.position(game, kind)?])
    }

    /// [`HashListFile::add_name`] for each name, in `game`'s `kind` file.
    pub fn add_names<'a>(
        &mut self,
        game: GlacierGame,
        kind: HashKind,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Result<AddNamesReport, RepositoryError> {
        let idx = self.position(game, kind)?;
        let file = &mut self.files[idx].file;

        let mut report = AddNamesReport::default();
        for name in names {
            match file.add_name(name) {
                AddName::Named => report.named += 1,
                AddName::AlreadyNamed => report.already_named += 1,
                AddName::NotInFile => report.not_in_file += 1,
                AddName::Collision { hash, existing } => {
                    report.collisions.insert(NameCollision {
                        hash,
                        existing,
                        name: kind.normalise(name).into_owned(),
                    });
                }
            }
        }

        if report.named > 0 {
            self.changed.insert(idx);
        }

        Ok(report)
    }

    /// [`HashListFile::add_hash`] for each hash, in `game`'s `kind` file. Returns how many were new.
    pub fn add_hashes(
        &mut self,
        game: GlacierGame,
        kind: HashKind,
        hashes: impl IntoIterator<Item = u32>,
    ) -> Result<usize, RepositoryError> {
        let idx = self.position(game, kind)?;
        let file = &mut self.files[idx].file;

        let added = hashes
            .into_iter()
            .filter(|&hash| file.add_hash(hash))
            .count();
        if added > 0 {
            self.changed.insert(idx);
        }

        Ok(added)
    }

    /// Writes each file whose JSON differs from what's on disk, creating folders as needed.
    /// Returns the paths it wrote, in path order.
    /// If a write fails, files written before it stay written. The error reports which file failed.
    ///
    /// Carriage returns are ignored when comparing. Files are always written with LF.
    pub fn save(&self) -> Result<Vec<PathBuf>, RepositoryError> {
        let mut written = Vec::new();

        for (idx, rf) in self.files.iter().enumerate() {
            let exists = rf.path.try_exists().map_err(io_error(&rf.path))?;
            if exists && !self.changed.contains(&idx) {
                continue;
            }

            let json = rf.file.to_json().map_err(|source| RepositoryError::Json {
                path: rf.path.clone(),
                source,
            })?;

            let unchanged = match fs::read(&rf.path) {
                Ok(current) => same_ignoring_cr(&current, json.as_bytes()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => return Err(io_error(&rf.path)(error)),
            };
            if unchanged {
                continue;
            }

            if let Some(parent) = rf.path.parent() {
                fs::create_dir_all(parent).map_err(io_error(parent))?;
            }
            fs::write(&rf.path, json).map_err(io_error(&rf.path))?;
            written.push(rf.path.clone());
        }

        Ok(written)
    }

    /// Named and total counts for each file, in path order.
    pub fn stats(&self) -> Vec<FileStats> {
        self.files
            .iter()
            .map(|rf| FileStats {
                path: rf.path.clone(),
                games: rf.file.games(),
                kind: rf.file.kind(),
                named: rf.file.named(),
                total: rf.file.len(),
            })
            .collect()
    }

    /// A hash list of every named entry, each under all of its file's games, ready for
    /// [`package`](SweetHashList::package) and [`package_legacy`](SweetHashList::package_legacy).
    /// Unnamed entries are left out.
    pub fn to_hash_list(&self, version: u32) -> SweetHashList {
        let mut games: HashMap<GlacierGame, GameHashes> = HashMap::new();

        for rf in &self.files {
            let kind = rf.file.kind();
            for game in rf.file.games().iter() {
                let map = games.entry(game).or_default().map_mut(kind);
                for (hash, name) in rf.file.entries() {
                    if let Some(name) = name {
                        map.insert(hash, name.to_owned());
                    }
                }
            }
        }

        SweetHashList::from_loaded(Some(version), games)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FileStats {
    pub path: PathBuf,
    pub games: GameSet,
    pub kind: HashKind,
    pub named: usize,
    pub total: usize,
}

/// What [`HashListRepository::add_names`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddNamesReport {
    pub named: usize,
    pub already_named: usize,
    pub not_in_file: usize,
    /// Names whose hash already has a different name. Each pair is listed once, in hash order.
    pub collisions: BTreeSet<NameCollision>,
}

/// Two names with the same hash. `existing` is in the repository, `name` was skipped.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NameCollision {
    pub hash: u32,
    pub existing: String,
    pub name: String,
}

impl fmt::Display for NameCollision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:08X} is already named {:?}; skipped {:?}, which has the same hash",
            self.hash, self.existing, self.name
        )
    }
}
