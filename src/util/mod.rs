pub mod cipher;

use std::io::{self, Read, Seek};

use binrw::{BinResult, Endian};
use glacier_commons::metadata::{
    LanguageCode, ReferenceFlags, ReferenceType, ResourceMetadata, ResourceReference, RuntimeID,
};

use crate::sweet::{SweetError, SweetResource, SweetResult};

/// Reads exactly `len` bytes. Unlike `#[br(count = len)]` on a `Vec<u8>`, `len` bytes
/// aren't allocated up front, so a corrupt length will error rather than panic or cause a huge allocation.
pub(crate) fn read_bytes<R: Read + Seek>(
    reader: &mut R,
    _endian: Endian,
    (len,): (u32,),
) -> BinResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.by_ref().take(len as u64).read_to_end(&mut bytes)?;
    if bytes.len() != len as usize {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    Ok(bytes)
}

pub(crate) fn new_metadata<T: SweetResource>(resource: &T) -> ResourceMetadata {
    ResourceMetadata {
        id: resource.id(),
        resource_type: T::RESOURCE_TYPE,
        compressed: ResourceMetadata::infer_compressed(T::RESOURCE_TYPE),
        scrambled: ResourceMetadata::infer_scrambled(T::RESOURCE_TYPE),
        references: vec![],
    }
}

/// YARP (Yet Another Reference Proxy)
pub(crate) trait MetadataExt {
    fn get_reference(&self, idx: u32) -> Option<RuntimeID>;
    fn add_install_reference(&mut self, rid: RuntimeID) -> SweetResult<usize>;
    fn add_weak_reference(
        &mut self,
        rid: RuntimeID,
        language_code: LanguageCode,
    ) -> SweetResult<usize>;
}

/// Adds `rid` with the given flags and returns its index.
/// A resource already referenced with the same flags returns its existing index.
/// An error is raised if the flags differ.
fn add_reference(
    metadata: &mut ResourceMetadata,
    rid: RuntimeID,
    reference_type: Option<ReferenceType>,
    language_code: Option<LanguageCode>,
) -> SweetResult<usize> {
    let mut flags = ReferenceFlags::default();
    flags.reference_type = reference_type.unwrap_or(flags.reference_type);
    flags.language = language_code;

    if let Some((idx, reference)) = metadata
        .references
        .iter()
        .enumerate()
        .find(|(_, r)| r.id == rid)
    {
        // A resource shared between languages is stored once, under the first language to use it.
        // Some H2016 files have Japanese entries which re-use the English wav and animation (AI dialog).
        // Anything else about the reference must still match.
        let ignoring_language = |f: ReferenceFlags| ReferenceFlags {
            language: None,
            ..f
        };
        if ignoring_language(reference.flags) != ignoring_language(flags) {
            return Err(SweetError::ConflictingReference {
                id: rid,
                existing: reference.flags,
                requested: flags,
            });
        }

        return Ok(idx);
    }

    metadata
        .references
        .push(ResourceReference { id: rid, flags });

    Ok(metadata.references.len() - 1)
}

impl MetadataExt for ResourceMetadata {
    fn get_reference(&self, idx: u32) -> Option<RuntimeID> {
        self.references.get(idx as usize).map(|r| r.id)
    }

    fn add_install_reference(&mut self, rid: RuntimeID) -> SweetResult<usize> {
        // Install with no language == ReferenceFlags::default()
        add_reference(self, rid, None, None)
    }

    fn add_weak_reference(
        &mut self,
        rid: RuntimeID,
        language_code: LanguageCode,
    ) -> SweetResult<usize> {
        add_reference(self, rid, Some(ReferenceType::Weak), Some(language_code))
    }
}
