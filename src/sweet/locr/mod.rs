use std::io::Cursor;

use binrw::{BinRead, BinWrite, BinWriterExt};
use glacier_commons::game::GlacierGame;
use glacier_commons::metadata::{LanguageCode, ResourceMetadata, ResourceType, RuntimeID};
use glacier_commons::{resource_type, rid};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::sweet::hashlist::HashKind;
use crate::sweet::{
    legacy, Rebuilt, SweetContext, SweetError, SweetResource, SweetResult, SweetWarning,
};
use crate::util::cipher::{is_symmetric, symmetric_decrypt, symmetric_encrypt};
use crate::util::{new_metadata, MetadataExt};

mod raw;

#[derive(Serialize, Deserialize, Debug)]
pub struct LocalizedTextResource {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: RuntimeID,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub load_all_languages: bool,
    pub languages: IndexMap<LanguageCode, IndexMap<String, String>>,
}

/// A missing language equals an empty one, since both rebuild the same. Older files have fewer
/// languages, and rebuilding adds the rest as empty.
impl PartialEq for LocalizedTextResource {
    fn eq(&self, other: &Self) -> bool {
        // Every language with strings in `a` has the same strings in `b`.
        let covered = |a: &Self, b: &Self| {
            a.languages
                .iter()
                .filter(|(_, strings)| !strings.is_empty())
                .all(|(lang, strings)| b.languages.get(lang) == Some(strings))
        };

        self.schema == other.schema
            && self.id == other.id
            && self.load_all_languages == other.load_all_languages
            && covered(self, other)
            && covered(other, self)
    }
}

impl SweetResource for LocalizedTextResource {
    const RESOURCE_TYPE: ResourceType = resource_type!("LOCR");
    const SCHEMA: &'static str =
        "https://tonytools.win/schemas/sweet/localizedtextresource.schema.json";

    fn id(&self) -> RuntimeID {
        self.id
    }

    fn from_json(cx: &SweetContext, json: &str) -> SweetResult<Self> {
        legacy::current_or_hmlanguages::<legacy::LocrJson>(cx, json)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self> {
        let mut cursor = Cursor::new(data);

        let load_all_languages = if raw::has_load_all_languages_byte(cx) {
            u8::read_le(&mut cursor)? == 0x1
        } else {
            false
        };

        // The offset table does not hold a count. Since the first language's data
        // starts immediately after it, the first offset gives the table's size.
        let table_start = cursor.position();
        let data_len = data.len() as u64;

        let mut offsets = Vec::with_capacity(cx.languages().len());
        let num_languages = loop {
            // If every entry so far == NO_LANGUAGE, and the file ends here, it means it only holds the table.
            if cursor.position() == data_len {
                break offsets.len();
            }

            let offset = u32::read_le(&mut cursor)?;
            offsets.push(offset);

            if offset != raw::NO_LANGUAGE {
                let offset = offset as u64;

                // Offset must point past the entries read so far
                if offset < cursor.position() {
                    return Err(SweetError::Malformed(
                        "a language offset points into the offset table",
                    ));
                }
                // The table is comprised of whole u32s
                if !(offset - table_start).is_multiple_of(4) {
                    return Err(SweetError::Malformed(
                        "the first language offset isn't aligned to the offset table",
                    ));
                }

                break ((offset - table_start) / 4) as usize;
            }
        };

        let cx = &cx.for_language_count(metadata.id, num_languages)?;

        // Read the rest of the table after the entries already read.
        for _ in offsets.len()..num_languages {
            offsets.push(u32::read_le(&mut cursor)?);
        }

        // Read every block first (even dropped languages'): the cipher is decided for the whole file.
        let mut end = cursor.position();
        let mut blocks = Vec::with_capacity(offsets.len());
        for offset in offsets {
            if offset == raw::NO_LANGUAGE {
                blocks.push(Vec::new());
                continue;
            }
            cursor.set_position(offset as u64);
            blocks.push(raw::Language::read(&mut cursor)?.strings);
            end = end.max(cursor.position());
        }

        if end != data_len {
            return Err(SweetError::Malformed(
                "trailing data after the last language",
            ));
        }

        let symmetric = is_symmetric(
            cx.game(),
            blocks.iter().flatten().map(|string| string.data.as_slice()),
        );

        let hashes = cx.hashes();
        let mut languages = IndexMap::new();
        // The zip skips dropped languages, which are always last.
        for (&language, block) in cx.languages().iter().zip(blocks) {
            let mut strings = IndexMap::new();
            for string in block {
                let hash = hashes.name_or_hex(HashKind::Line, string.hash);
                let text = match symmetric {
                    true => symmetric_decrypt(&string.data)?,
                    false => cx.xtea_decrypt(&string.data)?,
                };
                // A repeated LINE hash overwrites the earlier text in place, and the
                // repeat is dropped, so the rebuilt file won't match byte for byte.
                // This matches the game's behaviour when LOCR files with duplicate LINEs are read.
                if strings.insert(hash.clone(), text).is_some() {
                    cx.warn(metadata.id, SweetWarning::DuplicateLine { language, hash });
                }
            }
            languages.insert(language, strings);
        }

        Ok(LocalizedTextResource {
            schema: Some(Self::SCHEMA.into()),
            id: metadata.id,
            load_all_languages,
            languages,
        })
    }

    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt> {
        let symmetric = cx.symmetric();

        cx.check_languages(self.id, self.languages.keys())?;

        // Language data follows the prefix and the offset table.
        let data_start =
            raw::has_load_all_languages_byte(cx) as u32 + 4 * cx.languages().len() as u32;

        let mut offsets = Vec::with_capacity(cx.languages().len());
        let mut data = Cursor::new(Vec::new());

        // For some reason, Retail writes NO_LANGUAGE for an empty language iff other languages have strings.
        // When every language is empty, each one gets a real block with a count of zero.
        let all_empty = cx
            .languages()
            .iter()
            .filter_map(|lang| self.languages.get(lang))
            .all(IndexMap::is_empty);

        let hashes = cx.hashes();
        for lang in cx.languages() {
            let strings = self.languages.get(lang).filter(|s| !s.is_empty());

            if strings.is_none() && !all_empty {
                offsets.push(raw::NO_LANGUAGE);
                continue;
            }
            offsets.push(data_start + data.position() as u32);

            let strings = strings
                .into_iter()
                .flatten()
                .map(|(hash, text)| {
                    let hash = hashes.resolve(HashKind::Line, hash);
                    let data = match symmetric {
                        true => symmetric_encrypt(text),
                        false => cx.xtea_encrypt(text)?,
                    };
                    Ok(raw::Entry { hash, data })
                })
                .collect::<SweetResult<Vec<_>>>()?;

            raw::Language { strings }.write(&mut data)?;
        }

        let mut file = Cursor::new(Vec::new());
        if raw::has_load_all_languages_byte(cx) {
            file.write_le(&(self.load_all_languages as u8))?;
        }
        file.write_le(&offsets)?;
        let mut file = file.into_inner();
        file.extend_from_slice(&data.into_inner());

        let mut metadata = new_metadata(self);
        // KNT+ has the languages.ini resource as a dependency
        if cx.game() == GlacierGame::FL {
            metadata.add_install_reference(rid!("[assembly:/_glacier/ini/languages.ini].ini"))?;
        }

        Ok(Rebuilt {
            meta: metadata,
            file,
        })
    }

    /// An older file with fewer languages is rebuilt with the full language map.
    fn rebuild_may_differ(&self, cx: &SweetContext) -> bool {
        self.languages.len() < cx.languages().len()
    }
}
