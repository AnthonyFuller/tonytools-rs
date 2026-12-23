use glacier_commons::metadata::{ResourceMetadata, RuntimeID};

use crate::sweet::hashlist::HashKind;
use crate::sweet::{SweetContext, SweetError, SweetResult};
use crate::util::MetadataExt;

pub(super) struct ReadCtx<'a> {
    pub cx: SweetContext<'a>,
    pub metadata: &'a ResourceMetadata,
}

impl ReadCtx<'_> {
    pub fn reference(&self, idx: u32) -> SweetResult<RuntimeID> {
        self.metadata
            .get_reference(idx)
            .ok_or(SweetError::MissingReference {
                index: idx,
                count: self.metadata.references.len(),
            })
    }

    pub fn resolve_soundtag(&self, hash: u32) -> String {
        self.cx.hashes().name_or_hex(HashKind::Soundtag, hash)
    }

    pub fn resolve_switch(&self, hash: u32) -> String {
        self.cx.hashes().name_or_hex(HashKind::Switch, hash)
    }
}

pub(super) struct WriteCtx<'a> {
    pub cx: SweetContext<'a>,
    pub metadata: &'a mut ResourceMetadata,
}

impl WriteCtx<'_> {
    pub fn resolve_soundtag(&self, tag: &str) -> u32 {
        self.cx.hashes().resolve(HashKind::Soundtag, tag)
    }

    pub fn resolve_switch(&self, switch: &str) -> u32 {
        self.cx.hashes().resolve(HashKind::Switch, switch)
    }
}
