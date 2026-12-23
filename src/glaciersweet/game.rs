use std::{path::Path, str::FromStr};

use glacier_commons::{
    game::GlacierGame,
    metadata::{LanguageCode, ResourceMetadata, ResourceType},
};
use glacier_ini::ini_file::IniFile;
use rpkg_rs::{
    misc::resource_id::ResourceID,
    resource::{
        partition_manager::{PartitionManager, PartitionManagerPar},
        pdefs::{
            bond_parser::BondParser, h2016_parser::H2016Parser, hm2_parser::HM2Parser,
            hm3_parser::HM3Parser, GamePaths, PackageDefinitionParser, PackageDefinitionSource,
        },
        resource_info::ResourceInfo,
        resource_partition::ResourcePartition,
        runtime_resource_id::PlatformTag,
    },
};
use tonytools::sweet::retail_languages;

use crate::{append_ext, CliResult};

/// Text SMF leaves in pdef files it writes.
const SMF_MARKERS: [&str; 2] = ["smfpart", "Patched by Simple Mod Framework."];

/// The game's vanilla pdef (decrypted). Either the actual .txt file, or SMFv3's `.clean` copy if applicable.
fn vanilla_package_definition(path: &Path, game: rpkg_rs::GlacierGame) -> CliResult<String> {
    let text = decrypt_package_definition(path, game)?;
    if !SMF_MARKERS.iter().any(|marker| text.contains(marker)) {
        return Ok(text);
    }

    let clean = append_ext(path, ".clean");
    if !clean.exists() {
        return Err(format!(
            "{} has been changed by SMF, and there's no {} to use instead. \
             Either undeploy your mods or verify the game's files first",
            path.display(),
            clean.display()
        )
        .into());
    }
    decrypt_package_definition(&clean, game)
}

/// A packagedefinition.txt as text, decrypting it if it's encrypted.
fn decrypt_package_definition(path: &Path, game: rpkg_rs::GlacierGame) -> CliResult<String> {
    let data = std::fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;

    // Parser doesn't actually matter, the game will be converted to the relevant XTEA config.
    HM3Parser::decrypt_pdefs_to_str(&data, game.into())
        .map_err(|e| format!("couldn't decrypt {}: {e}", path.display()).into())
}

/// Mounts the game, refusing any game that SMFv3 has deployed to (and capping patch levels to 9).
pub fn mount(retail: &Path, game: GlacierGame) -> CliResult<PartitionManager> {
    let rpkg_game: rpkg_rs::GlacierGame = game.into();
    let paths = GamePaths::from_retail_directory(retail.to_path_buf(), rpkg_game.into())?;

    let pdef = vanilla_package_definition(&paths.package_definition_path, rpkg_game)?;
    let mut partitions = match game {
        GlacierGame::H1 => H2016Parser::parse(pdef.as_bytes()),
        GlacierGame::H2 => HM2Parser::parse(pdef.as_bytes()),
        GlacierGame::H3 => HM3Parser::parse(pdef.as_bytes()),
        GlacierGame::FL => BondParser::parse(pdef.as_bytes()),
    }?;
    for partition in &mut partitions {
        partition.set_max_patch_level(partition.patch_level.min(9));
    }

    let mut manager = PartitionManager::new(
        paths.runtime_path,
        rpkg_game,
        &PackageDefinitionSource::Custom(partitions),
    )?;
    manager.mount_partitions_par(|_, _| {})?;
    Ok(manager)
}

/// The game's languages: KNT's from languages.ini, the others from `retail_languages`.
pub fn languages(mgr: &PartitionManager, game: GlacierGame) -> CliResult<Vec<LanguageCode>> {
    if game != GlacierGame::FL {
        return Ok(retail_languages(game).to_vec());
    }

    let rrid = ResourceID::from_str("[assembly:/_glacier/ini/languages.ini].ini")
        .map_err(|e| format!("invalid languages.ini path: {e:?}"))?
        .into_rrid_with_platform("", PlatformTag::Pc);

    let partition = mgr
        .partitions_with_resource(&rrid)
        .into_iter()
        .next()
        .ok_or("the game has no languages.ini")?;

    let data = mgr
        .read_resource_from(partition, rrid)
        .map_err(|e| format!("couldn't read languages.ini: {e:?}"))?;

    let text = String::from_utf8(data).map_err(|_| "languages.ini isn't UTF-8")?;
    let ini = IniFile::from_content("languages.ini", &text)?;

    let languages = ini
        .get_option("Languages", "Languages")
        .map_err(|_| "languages.ini has no [Languages] Languages option")?;

    languages
        .split(',')
        .map(|l| {
            LanguageCode::try_from(l.trim())
                .map_err(|e| format!("invalid language {l:?} in languages.ini: {e}").into())
        })
        .collect()
}

/// The latest copy of every resource of the given types, with the partition it's in.
pub fn latest<'a>(
    mgr: &'a PartitionManager,
    types: &[ResourceType],
) -> Vec<(&'a ResourcePartition, &'a ResourceInfo)> {
    mgr.partitions
        .iter()
        .flat_map(|partition| {
            partition
                .latest_resources()
                .into_iter()
                .filter(|(resource, _)| types.iter().any(|t| resource.data_type() == t.as_ref()))
                .map(move |(resource, _)| (partition, resource))
        })
        .collect()
}

pub fn read(
    partition: &ResourcePartition,
    resource: &ResourceInfo,
    languages: &[LanguageCode],
) -> CliResult<(Vec<u8>, ResourceMetadata)> {
    let id = resource.rrid();
    let data = partition
        .read_resource(id)
        .map_err(|e| format!("couldn't read {id}: {e:?}"))?;

    let metadata = ResourceMetadata::from_rpkg_rs(resource, languages)
        .map_err(|e| format!("invalid metadata for {id}: {e:?}"))?;

    Ok((data, metadata))
}
