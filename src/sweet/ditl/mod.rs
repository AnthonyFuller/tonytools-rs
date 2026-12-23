use std::io::Cursor;

use binrw::{BinRead, BinWrite};
use glacier_commons::metadata::{ResourceMetadata, ResourceType, RuntimeID};
use glacier_commons::resource_type;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::sweet::hashlist::HashKind;
use crate::sweet::{
    legacy, Rebuilt, SweetContext, SweetError, SweetResource, SweetResult, SweetWarning,
};
use crate::util::{new_metadata, MetadataExt};

mod raw;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct DialogSoundTemplateList {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: RuntimeID,
    pub soundtags: IndexMap<String, RuntimeID>,
}

impl SweetResource for DialogSoundTemplateList {
    const RESOURCE_TYPE: ResourceType = resource_type!("DITL");
    const SCHEMA: &'static str = "https://tonytools.win/schemas/sweet/soundtaglist.schema.json";

    fn id(&self) -> RuntimeID {
        self.id
    }

    fn from_json(cx: &SweetContext, json: &str) -> SweetResult<Self> {
        legacy::current_or_hmlanguages::<legacy::DitlJson>(cx, json)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self> {
        let mut cursor = Cursor::new(data);
        let raw = raw::Ditl::read(&mut cursor)?;
        if cursor.position() != data.len() as u64 {
            return Err(SweetError::Malformed(
                "trailing data after the last sound tag",
            ));
        }

        let mut soundtags: IndexMap<String, RuntimeID> = IndexMap::new();
        let hashes = cx.hashes();
        for entry in raw.entries.into_iter() {
            let reference =
                metadata
                    .get_reference(entry.ref_index)
                    .ok_or(SweetError::MissingReference {
                        index: entry.ref_index,
                        count: metadata.references.len(),
                    })?;
            let tag = hashes.name_or_hex(HashKind::Soundtag, entry.tag_hash);

            // Duplicates are only kept if their event resources match (with a warning).
            // The same tag pointing to a different event resource is ambiguous and will emit an error.
            match soundtags.get(&tag) {
                None => {
                    soundtags.insert(tag, reference);
                }
                Some(&existing) if existing == reference => {
                    cx.warn(metadata.id, SweetWarning::DuplicateSoundtag { tag });
                }
                Some(&existing) => {
                    return Err(SweetError::ConflictingSoundtag {
                        tag,
                        existing,
                        duplicate: reference,
                    });
                }
            }
        }

        Ok(DialogSoundTemplateList {
            schema: Some(Self::SCHEMA.into()),
            id: metadata.id,
            soundtags,
        })
    }

    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt> {
        let mut metadata = new_metadata(self);

        let mut entries = Vec::with_capacity(self.soundtags.len());

        let hashes = cx.hashes();
        for (tag, rid) in &self.soundtags {
            let ref_index = metadata.add_install_reference(*rid)? as u32;
            let tag_hash = hashes.resolve(HashKind::Soundtag, tag);

            entries.push(raw::Entry {
                ref_index,
                tag_hash,
            });
        }

        let mut cursor = Cursor::new(Vec::new());
        raw::Ditl { entries }.write(&mut cursor)?;
        let file = cursor.into_inner();

        Ok(Rebuilt {
            meta: metadata,
            file,
        })
    }
}
