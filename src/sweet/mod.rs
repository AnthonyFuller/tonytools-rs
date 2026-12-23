use glacier_commons::metadata::{ResourceMetadata, ResourceType, RuntimeID};
use serde::{de::DeserializeOwned, Serialize};

mod context;
mod error;
mod game;
mod language;
mod legacy;

pub mod clng;
pub mod ditl;
pub mod dlge;
pub mod hashlist;
pub mod locr;
pub mod rtlv;

pub use context::{SweetContext, SweetOptions, UnknownLanguages};
pub use error::{report, SweetError, SweetResult, SweetWarning};
pub use game::{game_name, parse_game, UnknownGame};
pub use language::retail_languages;
pub use legacy::{is_hmlanguages_json, LegacyError};

/// A Sweet resource: its JSON form, converted from and rebuilt into the game's binary format.
///
/// `PartialEq` compares resources as converted, so two files that differ only in ways convert
/// normalises (e.g. DLGE container order) compare equal.
pub trait SweetResource: Serialize + DeserializeOwned + PartialEq {
    const RESOURCE_TYPE: ResourceType;
    const SCHEMA: &'static str;

    /// The resource's own id.
    fn id(&self) -> RuntimeID;

    /// Parses the resource's JSON. HMLanguages (legacy) JSON is upgraded, with a
    /// [`SweetWarning::LegacyJson`]; parsing with serde directly only accepts Sweet JSON.
    fn from_json(_cx: &SweetContext, json: &str) -> SweetResult<Self> {
        Ok(serde_json::from_str(json)?)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self>;
    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt>;

    /// Whether rebuilding this resource, as converted, may give different bytes without a warning
    /// even though nothing was lost.
    fn rebuild_may_differ(&self, _cx: &SweetContext) -> bool {
        false
    }

    fn upgrade(cx: &SweetContext, json: &str) -> SweetResult<Option<Self>> {
        if !is_hmlanguages_json(json)? {
            return Ok(None);
        }

        // Asking to upgrade makes the LegacyJson warning redundant.
        let warn = |id, w| {
            if !matches!(w, SweetWarning::LegacyJson) {
                cx.warn(id, w)
            }
        };
        Self::from_json(&cx.with_warnings(&warn), json).map(Some)
    }
}

/// Runs `$body` with `$R` set to the [`SweetResource`] type that handles the resource type `$rt`,
/// or evaluates `$fallback` if none does.
///
/// Rust closures can't be generic, so `|R| body` only looks like one: `body` is pasted into each
/// match arm with `R` as a type alias. Inside it, `?` and `return` act on the enclosing function,
/// and any local variables can be used.
///
/// ```
/// use glacier_commons::metadata::ResourceType;
/// use tonytools::match_sweet_resource_type;
/// use tonytools::sweet::SweetResource;
///
/// fn schema(rt: ResourceType) -> Option<&'static str> {
///     match_sweet_resource_type!(rt, |R| Some(R::SCHEMA), _ => None)
/// }
/// ```
#[macro_export]
macro_rules! match_sweet_resource_type {
    ($rt:expr, |$R:ident| $body:expr, _ => $fallback:expr $(,)?) => {
        $crate::match_sweet_resource_type!(@arms $rt, $R, $body, $fallback;
            $crate::sweet::clng::CascadingLanguageDependencies,
            $crate::sweet::ditl::DialogSoundTemplateList,
            $crate::sweet::dlge::SweetDialogEvent,
            $crate::sweet::locr::LocalizedTextResource,
            $crate::sweet::rtlv::RuntimeLocalizedVideo,
        )
    };

    (@arms $rt:expr, $R:ident, $body:expr, $fallback:expr; $($T:ty),+ $(,)?) => {
        match $rt {
            $(
                <$T as $crate::sweet::SweetResource>::RESOURCE_TYPE => {
                    #[allow(dead_code)]
                    type $R = $T;
                    $body
                }
            )+
            _ => $fallback,
        }
    };
}

/// The Sweet resource type a JSON file holds, by its name: e.g. DLGE for `foo.dlge.json`.
/// None if it isn't named like a Sweet resource.
pub fn sweet_json_resource_type(file_name: &str) -> Option<ResourceType> {
    let (_, ext) = file_name.strip_suffix(".json")?.rsplit_once('.')?;
    let rt: ResourceType = ext.to_uppercase().try_into().ok()?;
    match_sweet_resource_type!(rt, |R| Some(rt), _ => None)
}

#[derive(Debug)]
pub struct Rebuilt {
    pub file: Vec<u8>,
    pub meta: ResourceMetadata,
}
