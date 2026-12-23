use std::{num::ParseIntError, string::FromUtf8Error};

use glacier_commons::metadata::{
    LanguageCode, LanguageCodeError, ReferenceFlags, ResourceType, RuntimeID,
    RuntimeIDFromHashError,
};
use thiserror::Error;

use crate::sweet::dlge::SweetDialogEventError;
use crate::sweet::LegacyError;

/// `err` followed by all its sources, joined with ": ".
pub fn report(err: &(dyn std::error::Error + 'static)) -> String {
    let mut message = err.to_string();
    let mut source = err.source();
    while let Some(e) = source {
        message.push_str(": ");
        message.push_str(&e.to_string());
        source = e.source();
    }
    message
}

/// Errors from converting or rebuilding a Sweet resource.
///
/// Wrapped errors keep their detail in [`std::error::Error::source`], not in their own message.
/// Print the whole chain (see [`report`]) to see everything.
#[derive(Debug, Error)]
pub enum SweetError {
    /// The resource the error happened in. Added by [`SweetContext::convert`](crate::sweet::SweetContext::convert) and
    /// [`SweetContext::rebuild`](crate::sweet::SweetContext::rebuild), so format code never needs to pass the ID down.
    #[error("{ty} {id}")]
    Resource {
        ty: ResourceType,
        id: RuntimeID,
        #[source]
        source: Box<SweetError>,
    },

    // Wrapped errors
    #[error("JSON error")]
    Json(#[from] serde_json::Error),

    #[error("malformed binary data")]
    Binary(#[from] binrw::Error),

    #[error("text is not valid UTF-8")]
    Utf8(#[from] FromUtf8Error),

    #[error("invalid number")]
    ParseInt(#[from] ParseIntError),

    #[error("invalid RuntimeID")]
    RuntimeId(#[from] RuntimeIDFromHashError),

    #[error("invalid language code")]
    LanguageCode(#[from] LanguageCodeError),

    // Language map
    #[error("the file has {found} languages, but the language map has {expected}")]
    LanguageCountMismatch { found: usize, expected: usize },

    #[error("language '{0}' is not in the language map")]
    UnknownLanguage(LanguageCode),

    #[error("language '{0}' is present in the language map, but missing from input file")]
    MissingLanguage(LanguageCode),

    // References
    #[error("reference index {index} is out of range ({count} references)")]
    MissingReference { index: u32, count: usize },

    #[error("{id} is referenced with conflicting flags ({existing:?} and {requested:?})")]
    ConflictingReference {
        id: RuntimeID,
        existing: ReferenceFlags,
        requested: ReferenceFlags,
    },

    // Broken binary data
    #[error("malformed data: {0}")]
    Malformed(&'static str),

    // Format-specific (SweetDialogEventError is a separate enum because of how many there are)
    #[error("sound tag {tag} appears twice with differing events ({existing} and {duplicate})")]
    ConflictingSoundtag {
        tag: String,
        existing: RuntimeID,
        duplicate: RuntimeID,
    },

    #[error("a RuntimeLocalizedVideo needs at least one video")]
    NoVideos,

    #[error(transparent)]
    SweetDialogEvent(#[from] SweetDialogEventError),

    #[error(transparent)]
    Legacy(#[from] LegacyError),

    #[error("{0} isn't a Sweet resource type")]
    UnsupportedResourceType(ResourceType),
}

/// Something odd in a resource that was handled gracefully.
#[derive(Debug, Clone, Error)]
pub enum SweetWarning {
    /// A LOCR language has the same LINE hash more than once.
    /// The last text is kept (which is how the game handles it).
    #[error("{language} has LINE {hash} more than once - keeping the last text!")]
    DuplicateLine {
        language: LanguageCode,
        hash: String,
    },

    /// A resource has a language that isn't in the language list, and
    /// [`UnknownLanguages::Drop`](crate::sweet::UnknownLanguages::Drop) is set. Its data is left out.
    #[error("language '{language}' isn't in the language list - dropping it!")]
    UnknownLanguage { language: LanguageCode },

    #[error("the file has {found} languages, but the language map has {expected} - dropping the last {}!", .found - .expected)]
    ExtraLanguages { found: usize, expected: usize },

    /// Converting a CLNG that has fewer languages than the language list (likely an outdated resource).
    /// The converted JSON will be missing those languages, and will be unable to be rebuilt until they're added.
    #[error("language '{language}' isn't in the file - add a parent for it before rebuilding!")]
    MissingParent { language: LanguageCode },

    /// The JSON was HMLanguages (legacy) JSON, and was upgraded to Sweet JSON.
    #[error("this is a HMLanguages JSON, which is deprecated - it has been upgraded to Sweet!")]
    LegacyJson,

    /// A DITL repeats a sound tag with the same event. The repeat is dropped.
    #[error("sound tag {tag} is repeated - dropping the duplicate!")]
    DuplicateSoundtag { tag: String },

    /// A RTLV's video isn't in its references. Rebuilding adds it.
    #[error("the {language} video {video} isn't in the references - rebuilding will add it!")]
    UnreferencedVideo {
        language: LanguageCode,
        video: RuntimeID,
    },
}

impl SweetError {
    pub(crate) fn in_resource(self, ty: ResourceType, rid: RuntimeID) -> Self {
        Self::Resource {
            ty,
            id: rid,
            source: Box::new(self),
        }
    }
}

pub type SweetResult<T> = Result<T, SweetError>;
