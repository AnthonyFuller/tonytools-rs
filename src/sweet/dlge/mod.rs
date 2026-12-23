use std::io::Cursor;

use binrw::{BinRead, BinWriterExt};
use glacier_commons::metadata::{ResourceMetadata, ResourceType, RuntimeID};
use glacier_commons::resource_type;
use serde::{Deserialize, Serialize};

use self::containers::Containers;
use crate::sweet::{legacy, Rebuilt, SweetContext, SweetError, SweetResource, SweetResult};
use crate::util::{new_metadata, MetadataExt};

pub mod containers;
mod context;
mod error;
mod raw;
mod read;
mod write;

pub use error::SweetDialogEventError;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SweetDialogEvent {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: RuntimeID,
    pub ditl: RuntimeID,
    pub clng: RuntimeID,
    pub root: containers::DialogContainer,
}

fn read_raw(cx: &SweetContext, data: &[u8]) -> SweetResult<raw::Dlge> {
    let mut cursor = Cursor::new(data);
    let raw = raw::Dlge::read_args(&mut cursor, (cx,))?;
    if cursor.position() != data.len() as u64 {
        return Err(SweetError::Malformed("trailing data after the DLGE root"));
    }
    Ok(raw)
}

impl SweetResource for SweetDialogEvent {
    const RESOURCE_TYPE: ResourceType = resource_type!("DLGE");
    const SCHEMA: &'static str = "https://tonytools.win/schemas/sweet/dialogevent.schema.json";

    fn id(&self) -> RuntimeID {
        self.id
    }

    fn from_json(cx: &SweetContext, json: &str) -> SweetResult<Self> {
        legacy::current_or_hmlanguages::<legacy::DlgeJson>(cx, json)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self> {
        let (cx, raw) = match read_raw(cx, data) {
            Ok(raw) => (*cx, raw),
            Err(e) => (1..cx.languages().len())
                .rev()
                .find_map(|count| {
                    let cx = cx.with_language_count(count);
                    read_raw(&cx, data).ok().map(|raw| (cx, raw))
                })
                .ok_or(e)?,
        };
        let cx = &cx;

        let ctx = context::ReadCtx { cx: *cx, metadata };

        let mut containers = raw::index_containers(raw.containers)?;

        let root = read::build_dlge_container(&mut containers, &ctx, raw.root, 0)?;

        // Building the tree takes each container it uses, so a leftover would be silently lost.
        if let Some((idx, _)) = containers.first() {
            return Err(SweetDialogEventError::UnreachableContainer(idx.into_bits()).into());
        }

        Ok(SweetDialogEvent {
            schema: Some(Self::SCHEMA.into()),
            id: metadata.id,
            ditl: ctx.reference(raw.ditl_index)?,
            clng: ctx.reference(raw.clng_index)?,
            root,
        })
    }

    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt> {
        cx.check_languages(self.id, &write::tree_languages(&self.root))?;

        let mut metadata = new_metadata(self);

        metadata.add_install_reference(self.ditl)?;
        metadata.add_install_reference(self.clng)?;

        let mut ctx = context::WriteCtx {
            cx: *cx,
            metadata: &mut metadata,
        };
        let (containers, root) = write::build_raw_containers(&mut ctx, &self.root)?;

        let dlge = raw::Dlge {
            ditl_index: 0,
            clng_index: 1,
            containers,
            root,
        };

        let mut cursor = Cursor::new(Vec::new());
        cursor.write_le_args(&dlge, (cx,))?;

        Ok(Rebuilt {
            file: cursor.into_inner(),
            meta: metadata,
        })
    }

    /// Containers are written in our own order, not the original's.
    fn rebuild_may_differ(&self, _cx: &SweetContext) -> bool {
        true
    }
}

impl SweetDialogEvent {
    /// Every container in the event, depth-first from the root.
    pub fn containers(&self) -> Containers<'_> {
        self.root.iter()
    }
}
