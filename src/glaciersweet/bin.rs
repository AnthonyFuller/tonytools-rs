use std::{
    collections::BTreeSet,
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use glacier_commons::{
    game::GlacierGame,
    metadata::{LanguageCode, ResourceMetadata, ResourceType, RuntimeID},
    resource_type,
};
use glob::{glob_with, MatchOptions};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use rpkg_rs::resource::{resource_info::ResourceInfo, resource_partition::ResourcePartition};
use tonytools::{
    match_sweet_resource_type,
    sweet::{
        ditl::DialogSoundTemplateList,
        dlge::SweetDialogEvent,
        hashlist::{
            repository::{HashListRepository, RepositoryError},
            GameSet, HashKind, SweetHashList,
        },
        locr::LocalizedTextResource,
        parse_game, report, retail_languages, SweetContext, SweetError, SweetOptions,
        SweetResource, SweetWarning, UnknownLanguages,
    },
};

use crate::util::FoundHashes;

mod game;
mod util;

type CliResult<T = ()> = Result<T, Box<dyn Error>>;

#[derive(Parser, Debug)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Parses a resource type that tonytools supports, ignoring case.
fn sweet_resource_type(s: &str) -> Result<ResourceType, String> {
    let unsupported = || format!("{s} isn't a Sweet resource type");
    let rt: ResourceType = s.to_uppercase().parse().map_err(|_| unsupported())?;
    match_sweet_resource_type!(rt, |R| Ok(rt), _ => Err(unsupported()))
}

/// Parses a hash kind, ignoring case: soundtag, switch or line, or the repository's file
/// names (soundtags, cases, lines).
fn hash_kind(s: &str) -> Result<HashKind, String> {
    match s.to_ascii_lowercase().as_str() {
        "soundtag" | "soundtags" => Ok(HashKind::Soundtag),
        "switch" | "switches" | "case" | "cases" => Ok(HashKind::Switch),
        "line" | "lines" => Ok(HashKind::Line),
        _ => Err(format!(
            "{s} isn't a hash kind (expected soundtag, switch or line)"
        )),
    }
}

/// The game and resource type a resource command works on.
#[derive(Args, Debug)]
struct Target {
    /// H1, H2, H3 or KNT, ignoring case. Also accepts H2016, HM2016, HM2, HM3, FL and 007.
    #[arg(value_parser = parse_game)]
    game: GlacierGame,

    /// CLNG, DITL, DLGE, LOCR or RTLV.
    #[arg(value_parser = sweet_resource_type)]
    file_type: ResourceType,

    /// The game's languages in order, comma-separated (e.g. xx,en,fr). Defaults to the game's
    /// retail languages, which may be out of date if the game has added languages.
    #[arg(long, alias = "lang-map", value_delimiter = ',')]
    languages: Option<Vec<LanguageCode>>,
}

impl Target {
    /// `--languages`, or the game's retail languages.
    fn languages(&self) -> &[LanguageCode] {
        self.languages
            .as_deref()
            .unwrap_or(retail_languages(self.game))
    }
}

#[derive(Subcommand, Debug)]
enum Command {
    #[command(flatten)]
    Resource(ResourceCommand),
    /// Manage a Sweet hash list repository.
    #[command(subcommand)]
    Hashes(HashesCommand),
}

/// The commands that work on a game's resource of one type.
#[derive(Subcommand, Debug)]
enum ResourceCommand {
    /// Converts a resource, and its metadata, to Sweet JSON.
    Convert {
        #[command(flatten)]
        target: Target,

        input: PathBuf,

        output: PathBuf,

        /// The resource's metadata. Defaults to <INPUT>.metadata.json.
        #[arg(long)]
        meta_path: Option<PathBuf>,

        #[command(flatten)]
        options: ConvertOptions,
    },
    /// Rebuilds a resource, and its metadata, from Sweet JSON.
    Rebuild {
        #[command(flatten)]
        target: Target,

        input: PathBuf,

        output: PathBuf,

        /// Where to write the metadata. Defaults to <OUTPUT>.metadata.json.
        #[arg(long)]
        meta_path: Option<PathBuf>,

        #[command(flatten)]
        options: RebuildOptions,
    },
    /// Upgrades HMLanguages JSON (from tonytools 1.x or HMLanguages) to Sweet JSON.
    /// A file that's already Sweet JSON isn't touched.
    Upgrade {
        #[command(flatten)]
        target: Target,

        input: PathBuf,

        /// Where to write the upgraded JSON. Defaults to upgrading them in place.
        output: Option<PathBuf>,

        #[command(flatten)]
        options: UpgradeOptions,
    },
    /// Runs a command on every matching file in a folder.
    #[command(subcommand)]
    Batch(BatchCommand),
}

impl ResourceCommand {
    fn target(&self) -> &Target {
        match self {
            Self::Convert { target, .. }
            | Self::Rebuild { target, .. }
            | Self::Upgrade { target, .. }
            | Self::Batch(
                BatchCommand::Convert { target, .. }
                | BatchCommand::Rebuild { target, .. }
                | BatchCommand::Upgrade { target, .. },
            ) => target,
        }
    }
}

#[derive(Subcommand, Debug)]
enum BatchCommand {
    /// Converts every resource (with their .metadata.json) in a folder to Sweet JSON.
    Convert {
        #[command(flatten)]
        target: Target,

        input_folder: PathBuf,

        output_folder: PathBuf,

        #[arg(long)]
        recursive: bool,

        #[command(flatten)]
        options: ConvertOptions,
    },
    /// Rebuilds every Sweet JSON file in a folder.
    Rebuild {
        #[command(flatten)]
        target: Target,

        input_folder: PathBuf,

        output_folder: PathBuf,

        #[arg(long)]
        recursive: bool,

        #[command(flatten)]
        options: RebuildOptions,
    },
    /// Upgrades every HMLanguages JSON file in a folder to Sweet JSON.
    /// Files that are already Sweet JSON are skipped.
    Upgrade {
        #[command(flatten)]
        target: Target,

        input_folder: PathBuf,

        /// Where to write the upgraded files. Defaults to upgrading them in place.
        output_folder: Option<PathBuf>,

        #[arg(long)]
        recursive: bool,

        #[command(flatten)]
        options: UpgradeOptions,
    },
}

#[derive(Subcommand, Debug)]
enum HashesCommand {
    /// Names hashes in a repository from a text file of names, one per line.
    Add {
        repository: PathBuf,

        /// H1, H2, H3, or KNT. WOA can be used to add to H1, H2, and H3 at once.
        #[arg(value_name = "GAME", value_parser = game_set)]
        games: GameSet,

        /// soundtag, switch, or line
        #[arg(value_parser = hash_kind)]
        kind: HashKind,

        names: PathBuf,
    },
    /// Adds every hash in a game's LOCR, DLGE, and DITL resources to a repository, unnamed.
    Find {
        repository: PathBuf,

        #[arg(value_parser = parse_game)]
        game: GlacierGame,

        /// The game's Retail folder.
        retail_path: PathBuf,
    },
    /// Names hashes from a game's REPO (for LINEs) and DSWB/WSWB (switches) resources.
    /// Only hashes already in the repository are named, so be sure to run `find` first.
    Populate {
        repository: PathBuf,

        #[arg(value_parser = parse_game)]
        game: GlacierGame,

        /// The game's Retail folder.
        retail_path: PathBuf,
    },
    /// Prints how many of each file's hashes are named.
    Stats {
        repository: PathBuf,

        /// Print JSON, for scripts.
        #[arg(long)]
        json: bool,
    },
    /// Packages a repository as a hash list.
    #[command(group = clap::ArgGroup::new("outputs").required(true).multiple(true))]
    Package {
        repository: PathBuf,

        version: u32,

        /// Where to write the G2SW hash list.
        #[arg(long, group = "outputs")]
        g2sw: Option<PathBuf>,

        /// Where to write the legacy HMLA hash list, for older clients.
        #[arg(long, group = "outputs")]
        hmla: Option<PathBuf>,
    },
}

#[derive(Args, Clone, Copy, Debug)]
struct ConvertOptions {
    /// [DLGE] Write Random weights as exact hex strings instead of rounded floats.
    #[arg(long)]
    hex_precision: bool,
}

#[derive(Args, Clone, Copy, Debug)]
struct RebuildOptions {
    /// [H2016 LOCR] Use the symmetric cipher instead of XTEA, for builds that require it.
    #[arg(long)]
    symmetric: bool,

    /// Drop languages that aren't in the language list (with a warning) instead of failing,
    /// e.g. when porting a resource from another game.
    #[arg(long)]
    drop_unknown_languages: bool,
}

#[derive(Args, Clone, Copy, Debug)]
struct UpgradeOptions {
    /// [H2016 LOCR] Allow upgrading files with `symmetric: true`.
    /// Sweet JSON doesn't record this, so they would need to be manually rebuilt with --symmetric.
    #[arg(long)]
    symmetric: bool,
}

impl From<ConvertOptions> for SweetOptions {
    fn from(o: ConvertOptions) -> Self {
        SweetOptions {
            hex_precision: o.hex_precision,
            ..Default::default()
        }
    }
}

impl From<RebuildOptions> for SweetOptions {
    fn from(o: RebuildOptions) -> Self {
        SweetOptions {
            symmetric: o.symmetric,
            unknown_languages: match o.drop_unknown_languages {
                true => UnknownLanguages::Drop,
                false => UnknownLanguages::Error,
            },
            ..Default::default()
        }
    }
}

impl From<UpgradeOptions> for SweetOptions {
    fn from(o: UpgradeOptions) -> Self {
        SweetOptions {
            symmetric: o.symmetric,
            ..Default::default()
        }
    }
}

fn print_warning(id: RuntimeID, warning: SweetWarning) {
    eprintln!("warning: {id}: {warning}");
}

/// Hash lists to look for, in order of preference.
const HASH_LISTS: [&str; 2] = ["hash_list.g2sw", "hash_list.hmla"];

fn load_hash_list() -> CliResult<SweetHashList> {
    let exe = std::env::current_exe()?;

    for name in HASH_LISTS {
        let path = exe.with_file_name(name);
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!("couldn't read the hash list ({}): {e}", path.display()).into())
            }
        };

        return SweetHashList::load(&data).map_err(|e| {
            format!(
                "couldn't load the hash list ({}): {}",
                path.display(),
                report(&e)
            )
            .into()
        });
    }

    eprintln!(
        "warning: no hash list ({}) next to {}, so names will be written as hashes",
        HASH_LISTS.join(" or "),
        exe.display()
    );
    Ok(SweetHashList::default())
}

fn read(path: &Path) -> CliResult<Vec<u8>> {
    fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()).into())
}

fn read_to_string(path: &Path) -> CliResult<String> {
    fs::read_to_string(path).map_err(|e| format!("couldn't read {}: {e}", path.display()).into())
}

fn write(path: &Path, contents: impl AsRef<[u8]>) -> CliResult {
    fs::write(path, contents).map_err(|e| format!("couldn't write {}: {e}", path.display()).into())
}

fn convert_file(
    cx: &SweetContext,
    rt: ResourceType,
    input: &Path,
    meta_path: &Path,
    output: &Path,
) -> CliResult {
    let data = read(input)?;
    let meta: ResourceMetadata = serde_json::from_slice(&read(meta_path)?)
        .map_err(|e| format!("invalid metadata in {}: {e}", meta_path.display()))?;

    let json = match_sweet_resource_type!(
        rt,
        |R| serde_json::to_string(&cx.convert::<R>(&data, &meta)?)?,
        _ => return Err(SweetError::UnsupportedResourceType(rt).into())
    );
    write(output, json)
}

fn rebuild_file(
    cx: &SweetContext,
    rt: ResourceType,
    input: &Path,
    output: &Path,
    meta_path: &Path,
) -> CliResult {
    let json = read_to_string(input)?;
    let rebuilt = match_sweet_resource_type!(
        rt,
        |R| cx.rebuild(&R::from_json(cx, &json)?)?,
        _ => return Err(SweetError::UnsupportedResourceType(rt).into())
    );
    write(output, &rebuilt.file)?;
    write(meta_path, serde_json::to_string(&rebuilt.meta)?)
}

/// Upgrades `input` to Sweet JSON and writes it to `output`. Returns false, without writing
/// anything, if `input` was already Sweet JSON.
fn upgrade_file(
    cx: &SweetContext,
    rt: ResourceType,
    input: &Path,
    output: &Path,
) -> CliResult<bool> {
    let Some(json) = cx.upgrade_json(rt, &read_to_string(input)?)? else {
        return Ok(false);
    };
    write(output, json)?;
    Ok(true)
}

fn append_ext(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn strip_suffix_ignore_case<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let split = name.len().checked_sub(suffix.len())?;
    let (stem, tail) = (name.get(..split)?, name.get(split..)?);
    tail.eq_ignore_ascii_case(suffix).then_some(stem)
}

fn batch(
    input: &Path,
    output: &Path,
    recursive: bool,
    pattern: &str,
    done_verb: &str,
    f: impl Fn(&Path, &Path) -> CliResult<bool> + Sync,
) -> CliResult<ExitCode> {
    if !input.is_dir() {
        return Err(format!("{} isn't a folder", input.display()).into());
    }

    let input = &std::path::absolute(input)?;
    let folder = input
        .to_str()
        .ok_or("the input folder's path isn't valid UTF-8")?;
    let mut full_pattern = glob::Pattern::escape(folder);
    if recursive {
        full_pattern.push_str("/**");
    }
    full_pattern.push('/');
    full_pattern.push_str(pattern);

    let options = MatchOptions {
        case_sensitive: false,
        ..MatchOptions::new()
    };

    let mut failed = 0usize;
    let mut paths = Vec::new();
    for entry in glob_with(&full_pattern, options)? {
        match entry {
            Ok(path) => paths.push(path),
            Err(e) => {
                failed += 1;
                eprintln!("error: {e}");
            }
        }
    }

    enum Outcome {
        Done,
        Skipped,
        /// The error as text: `Box<dyn Error>` isn't `Send`, so it can't leave its thread.
        Failed(String),
    }

    println!("Processing {} files...", paths.len());

    let outcomes: Vec<Outcome> = paths
        .par_iter()
        .map(|path| {
            let result = path
                .parent()
                .and_then(|parent| parent.strip_prefix(input).ok())
                .ok_or_else(|| format!("not inside {}", input.display()).into())
                .and_then(|relative| {
                    let dir = output.join(relative);
                    fs::create_dir_all(&dir)
                        .map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
                    f(path, &dir)
                });

            match result {
                Ok(true) => Outcome::Done,
                Ok(false) => Outcome::Skipped,
                Err(e) => Outcome::Failed(report(e.as_ref())),
            }
        })
        .collect();

    let (mut done, mut skipped) = (0usize, 0usize);
    for (path, outcome) in paths.iter().zip(outcomes) {
        match outcome {
            Outcome::Done => {
                done += 1;
                println!("{done_verb} {}", path.display());
            }
            Outcome::Skipped => skipped += 1,
            Outcome::Failed(e) => {
                failed += 1;
                eprintln!("error: {}: {e}", path.display());
            }
        }
    }

    match skipped {
        0 => println!("{done} {done_verb}, {failed} failed."),
        _ => println!("{done} {done_verb}, {skipped} skipped, {failed} failed."),
    }
    Ok(match failed {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

fn run_resource(command: ResourceCommand) -> CliResult<ExitCode> {
    let target = command.target();
    let (game, rt) = (target.game, target.file_type);
    let languages = target.languages().to_vec();
    let hash_list = load_hash_list()?;

    // One context for the game.
    let cx = SweetContext::new(&hash_list, game, &languages).with_warnings(&print_warning);
    let json_suffix = format!(".{}.json", rt.to_string().to_lowercase());

    match command {
        ResourceCommand::Convert {
            input,
            output,
            meta_path,
            options,
            ..
        } => {
            let meta_path = meta_path.unwrap_or_else(|| append_ext(&input, ".metadata.json"));
            convert_file(
                &cx.with_options(options.into()),
                rt,
                &input,
                &meta_path,
                &output,
            )?;
            println!("Converted {rt} to JSON.");
        }
        ResourceCommand::Rebuild {
            input,
            output,
            meta_path,
            options,
            ..
        } => {
            let meta_path = meta_path.unwrap_or_else(|| append_ext(&output, ".metadata.json"));
            rebuild_file(
                &cx.with_options(options.into()),
                rt,
                &input,
                &output,
                &meta_path,
            )?;
            println!("Rebuilt {rt} from JSON.");
        }
        ResourceCommand::Upgrade {
            input,
            output,
            options,
            ..
        } => {
            let output = output.as_deref().unwrap_or(&input);
            match upgrade_file(&cx.with_options(options.into()), rt, &input, output)? {
                true => println!("Upgraded {rt} JSON."),
                false => println!("Already Sweet JSON, so there's nothing to do."),
            }
        }
        ResourceCommand::Batch(BatchCommand::Convert {
            input_folder,
            output_folder,
            recursive,
            options,
            ..
        }) => {
            let cx = cx.with_options(options.into());
            return batch(
                &input_folder,
                &output_folder,
                recursive,
                &format!("*.{rt}"),
                "converted",
                |path, dir| {
                    let name = path.file_name().ok_or("no file name")?;
                    // "<name>.LOCR" -> "<name>.locr.json"
                    let output = append_ext(&dir.join(name).with_extension(""), &json_suffix);
                    convert_file(&cx, rt, path, &append_ext(path, ".metadata.json"), &output)?;
                    Ok(true)
                },
            );
        }
        ResourceCommand::Batch(BatchCommand::Rebuild {
            input_folder,
            output_folder,
            recursive,
            options,
            ..
        }) => {
            let cx = cx.with_options(options.into());
            return batch(
                &input_folder,
                &output_folder,
                recursive,
                &format!("*{json_suffix}"),
                "rebuilt",
                |path, dir| {
                    // "<name>.locr.json" -> "<name>.LOCR", keeping any dots inside the name.
                    let stem = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(|name| strip_suffix_ignore_case(name, &json_suffix))
                        .ok_or("unexpected file name")?;
                    let output = dir.join(format!("{stem}.{rt}"));
                    rebuild_file(
                        &cx,
                        rt,
                        path,
                        &output,
                        &append_ext(&output, ".metadata.json"),
                    )?;
                    Ok(true)
                },
            );
        }
        ResourceCommand::Batch(BatchCommand::Upgrade {
            input_folder,
            output_folder,
            recursive,
            options,
            ..
        }) => {
            let cx = cx.with_options(options.into());
            return batch(
                &input_folder,
                output_folder.as_deref().unwrap_or(&input_folder),
                recursive,
                &format!("*{json_suffix}"),
                "upgraded",
                |path, dir| {
                    let name = path.file_name().ok_or("no file name")?;
                    upgrade_file(&cx, rt, path, &dir.join(name))
                },
            );
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// Opens a hash list repository, printing each problem if it isn't valid.
fn open_repository(path: &Path) -> CliResult<HashListRepository> {
    HashListRepository::open(path).map_err(|e| {
        if let RepositoryError::Invalid(problems) = &e {
            for problem in problems {
                eprintln!("{problem}");
            }
        }
        e.into()
    })
}

/// Prints how much of `game`'s `kind` file is named, with its path relative to `repository`.
fn print_file_progress(
    repo: &HashListRepository,
    repository: &Path,
    game: GlacierGame,
    kind: HashKind,
) -> CliResult {
    let file = repo.file(game, kind)?;
    let path = file.path.strip_prefix(repository).unwrap_or(&file.path);
    let (named, total) = (file.file.named(), file.file.len());
    println!(
        "{} now has {named} of {total} hashes named ({:.2}%).",
        path.display(),
        named as f64 / total.max(1) as f64 * 100.0
    );
    Ok(())
}

/// The REPO fields that are known to contain LINE names.
const REPO_LINE_KEYS: [&str; 4] = ["Name", "Name_LOC", "Description", "Description_LOC"];

/// LINE names from a REPO resource.
fn repo_line_names(data: &[u8]) -> CliResult<Vec<String>> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data); // in case of a UTF-8 BOM
    let entries: Vec<serde_json::Value> = serde_json::from_slice(data)?;
    Ok(entries
        .iter()
        .flat_map(|entry| {
            REPO_LINE_KEYS
                .iter()
                .filter_map(|key| entry.get(key)?.as_str())
        })
        .map(|name| HashKind::Line.normalise(name).into_owned())
        .collect())
}

/// A DSWB's switch group name and its switches' names.
fn dswb_switch_names(game: GlacierGame, data: &[u8]) -> CliResult<Vec<String>> {
    macro_rules! names {
        ($game:ident) => {{
            let dswb: glacier_bin1::game::$game::DSWB = glacier_bin1::deserialize(data)?;
            std::iter::once(dswb.name.to_string())
                .chain(dswb.switches.iter().map(|switch| switch.name.to_string()))
                .collect()
        }};
    }

    Ok(match game {
        GlacierGame::H1 => names!(h1),
        GlacierGame::H2 => names!(h2),
        GlacierGame::H3 => names!(h3),
        GlacierGame::FL => names!(fl),
    })
}

/// Adds one resource's hashes to `found`.
fn scan_resource(
    found: &mut FoundHashes,
    cx: &SweetContext,
    partition: &ResourcePartition,
    resource: &ResourceInfo,
    languages: &[LanguageCode],
) -> CliResult {
    let (data, metadata) = game::read(partition, resource, languages)?;
    match metadata.resource_type {
        LocalizedTextResource::RESOURCE_TYPE => found.locr(&cx.convert(&data, &metadata)?),
        SweetDialogEvent::RESOURCE_TYPE => found.dlge(&cx.convert(&data, &metadata)?),
        DialogSoundTemplateList::RESOURCE_TYPE => found.ditl(&cx.convert(&data, &metadata)?),
        _ => unreachable!(),
    }
}

/// Parses a game as [`parse_game`] does, or `WOA` for H1, H2 and H3.
fn game_set(s: &str) -> Result<GameSet, String> {
    if s.eq_ignore_ascii_case("WOA") {
        return Ok(GameSet::WOA);
    }
    parse_game(s)
        .map(GameSet::single)
        .map_err(|e| format!("{e}, or WOA for H1, H2 and H3"))
}

fn run_hashes(command: HashesCommand) -> CliResult<ExitCode> {
    match command {
        HashesCommand::Add {
            repository,
            games,
            kind,
            names,
        } => {
            let mut repo = open_repository(&repository)?;

            let contents = read_to_string(&names)?;
            let names: Vec<&str> = contents
                .trim_start_matches('\u{feff}')
                .lines()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect();

            let mut reports = Vec::new();
            let mut done = GameSet::EMPTY;
            for game in games.iter() {
                // Games can share a file, which only needs adding to once.
                if done.contains(game) {
                    continue;
                }
                let file_games = repo.file(game, kind)?.file.games();
                done |= file_games;

                let report = repo.add_names(game, kind, names.iter().copied())?;
                for collision in &report.collisions {
                    eprintln!("warning: {file_games}: {kind} {collision}");
                }

                reports.push((game, file_games, report));
            }

            for path in repo.save()? {
                println!("Updated {}", path.display());
            }

            for (game, file_games, report) in reports {
                println!(
                    "{file_games}: named {} {kind} hashes from {} names ({} not in the \
                    repository, {} already named, {} collisions).",
                    report.named,
                    names.len(),
                    report.not_in_file,
                    report.already_named,
                    report.collisions.len()
                );

                print_file_progress(&repo, &repository, game, kind)?;
            }
        }
        HashesCommand::Find {
            repository,
            game,
            retail_path,
        } => {
            let mut repo = open_repository(&repository)?;

            // Early out if we're missing a kind's file.
            for kind in HashKind::ALL_KINDS {
                repo.file(game, kind)?;
            }

            let mgr = game::mount(&retail_path, game)?;
            let languages = game::languages(&mgr, game)?;

            let empty_hash_list = SweetHashList::default();
            let cx =
                SweetContext::new(&empty_hash_list, game, &languages).with_warnings(&|_, _| {});

            let resources = game::latest(
                &mgr,
                &[
                    LocalizedTextResource::RESOURCE_TYPE,
                    SweetDialogEvent::RESOURCE_TYPE,
                    DialogSoundTemplateList::RESOURCE_TYPE,
                ],
            );
            println!("Scanning {} resources...", resources.len());

            let (found, mut errors) = resources
                .par_iter()
                .fold(
                    || (FoundHashes::default(), Vec::new()),
                    |(mut found, mut errors), (partition, resource)| {
                        if let Err(e) =
                            scan_resource(&mut found, &cx, partition, resource, &languages)
                        {
                            errors.push((resource.rrid().to_string(), report(e.as_ref())));
                        }

                        (found, errors)
                    },
                )
                .reduce(
                    || (FoundHashes::default(), Vec::new()),
                    |(mut found, mut errors), (more, more_errors)| {
                        found.merge(more);
                        errors.extend(more_errors);

                        (found, errors)
                    },
                );

            // Threads finish in any order, sort the output so it is stable between runs.
            errors.sort();
            for (id, error) in &errors {
                eprintln!("error: {id}: {error}");
            }
            let failed = errors.len();

            let mut summary = Vec::new();
            for kind in HashKind::ALL_KINDS {
                let set = found.set(kind);
                let new = repo.add_hashes(game, kind, set.iter().copied())?;
                summary.push((kind, set.len(), new));
            }

            for path in repo.save()? {
                println!("Updated {}", path.display());
            }

            for (kind, total, new) in summary {
                println!("Found {total} {kind} hashes ({new} new).");
            }

            if failed > 0 {
                eprintln!("{failed} resources couldn't be scanned, their hashes weren't added.");
                return Ok(ExitCode::FAILURE);
            }
        }
        HashesCommand::Populate {
            repository,
            game,
            retail_path,
        } => {
            let mut repo = open_repository(&repository)?;

            // Fail if we're missing any of the two required kinds.
            for kind in [HashKind::Line, HashKind::Switch] {
                repo.file(game, kind)?;
            }

            let mgr = game::mount(&retail_path, game)?;
            let languages = game::languages(&mgr, game)?;

            const REPO: ResourceType = resource_type!("REPO");
            const DSWB: ResourceType = resource_type!("DSWB");
            const WSWB: ResourceType = resource_type!("WSWB");
            let resources = game::latest(&mgr, &[REPO, DSWB, WSWB]);
            println!("Reading {} resources...", resources.len());

            let mut lines = BTreeSet::new();
            let mut switches = BTreeSet::new();
            let mut failed = 0usize;
            for (partition, resource) in resources {
                let result = (|| -> CliResult {
                    let (data, metadata) = game::read(partition, resource, &languages)?;
                    match metadata.resource_type {
                        REPO => lines.extend(repo_line_names(&data)?),
                        DSWB | WSWB => switches.extend(dswb_switch_names(game, &data)?),
                        _ => unreachable!(),
                    }
                    Ok(())
                })();

                if let Err(e) = result {
                    failed += 1;
                    eprintln!("error: {}: {}", resource.rrid(), report(e.as_ref()));
                }
            }

            let mut reports = Vec::new();
            for (kind, names) in [(HashKind::Switch, &switches), (HashKind::Line, &lines)] {
                let report = repo.add_names(game, kind, names.iter().map(String::as_str))?;
                for collision in &report.collisions {
                    eprintln!("warning: {kind} {collision}");
                }
                reports.push((kind, names.len(), report));
            }

            for path in repo.save()? {
                println!("Updated {}", path.display());
            }

            for (kind, total, report) in reports {
                println!(
                    "Named {} {kind} hashes from {total} names ({} not in the repository, {} \
                     already named, {} collisions).",
                    report.named,
                    report.not_in_file,
                    report.already_named,
                    report.collisions.len()
                );

                print_file_progress(&repo, &repository, game, kind)?;
            }

            if failed > 0 {
                eprintln!("{failed} resources couldn't be read, their names weren't added.");
                return Ok(ExitCode::FAILURE);
            }
        }
        HashesCommand::Stats { repository, json } => {
            let mut stats = open_repository(&repository)?.stats();
            for s in &mut stats {
                if let Ok(relative) = s.path.strip_prefix(&repository) {
                    s.path = relative.to_path_buf();
                }
            }

            if json {
                println!("{}", serde_json::to_string(&stats)?);
                return Ok(ExitCode::SUCCESS);
            }

            let rows: Vec<_> = stats
                .iter()
                .map(|s| {
                    (
                        s.path.display().to_string(),
                        s.games.to_string(),
                        s.named,
                        s.total,
                    )
                })
                .collect();
            let path_w = rows
                .iter()
                .map(|r| r.0.len())
                .chain(["File".len()])
                .max()
                .unwrap_or(0);
            let games_w = rows
                .iter()
                .map(|r| r.1.len())
                .chain(["Games".len()])
                .max()
                .unwrap_or(0);
            let num_w = rows
                .iter()
                .map(|r| r.3.to_string().len())
                .max()
                .unwrap_or(1)
                .max("Total".len());

            println!(
                "{:<path_w$}  {:<games_w$}  {:>num_w$} / {:>num_w$}",
                "File", "Games", "Named", "Total"
            );

            for (path, games, named, total) in rows {
                let percent = match total {
                    0 => "-".to_owned(),
                    _ => format!("{:.2}%", named as f64 / total as f64 * 100.0),
                };
                println!("{path:<path_w$}  {games:<games_w$}  {named:>num_w$} / {total:>num_w$}  {percent:>7}");
            }
        }
        HashesCommand::Package {
            repository,
            version,
            g2sw,
            hmla,
        } => {
            let hash_list = open_repository(&repository)?.to_hash_list(version);

            // Package before writing so any failures don't leave half-written output.
            let g2sw_data = g2sw.is_some().then(|| hash_list.package()).transpose()?;
            let hmla_data = hmla
                .is_some()
                .then(|| hash_list.package_legacy())
                .transpose()?;

            for (path, data) in [(g2sw, g2sw_data), (hmla, hmla_data)] {
                if let (Some(path), Some(data)) = (path, data) {
                    write(&path, &data)?;
                    println!("Wrote {}", path.display());
                }
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn run(cli: Cli) -> CliResult<ExitCode> {
    match cli.command {
        Command::Resource(command) => run_resource(command),
        Command::Hashes(command) => run_hashes(command),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {}", report(e.as_ref()));
            ExitCode::FAILURE
        }
    }
}
