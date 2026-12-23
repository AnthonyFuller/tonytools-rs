use glacier_commons::metadata::LanguageCode;
use indexmap::IndexMap;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use thiserror::Error;

use crate::sweet::{SweetContext, SweetResource, SweetResult, SweetWarning};

mod clng;
mod ditl;
mod dlge;
mod locr;
mod rtlv;

pub(crate) use clng::ClngJson;
pub(crate) use ditl::DitlJson;
pub(crate) use dlge::DlgeJson;
pub(crate) use locr::LocrJson;
pub(crate) use rtlv::RtlvJson;

/// Errors from upgrading HMLanguages (legacy) JSON to Sweet JSON.
#[derive(Debug, Error)]
pub enum LegacyError {
    #[error(
        "the file has a top-level `hash`, so it was read as HMLanguages JSON, but it isn't valid HMLanguages JSON"
    )]
    Json(#[source] serde_json::Error),

    /// An HMLanguages WavFile's default audio (which was always en's) differs from en's own.
    #[error("WavFile '{wav}': `{field}` differs from en's own value")]
    ConflictingDefault { wav: String, field: &'static str },

    /// HMLanguages CLNG stored each parent as a bool: the index of the first or second language.
    #[error(
        "language '{language}' has parent index {index}, but the language map doesn't have one"
    )]
    ParentOutOfRange {
        language: LanguageCode,
        index: usize,
    },

    /// HMLanguages never read or wrote 007 First Light's DLGE format correctly, so an HMLanguages
    /// file can't be for it.
    #[error(
        "HMLanguages DLGE JSON can't be used for 007 First Light: convert the game's file again instead"
    )]
    KntDialogEvent,

    /// HMLanguages LOCR could ask for the symmetric cipher itself. Now only the caller can, through
    /// [`SweetOptions::symmetric`](crate::sweet::SweetOptions::symmetric).
    #[error("the file has `symmetric: true`, but the symmetric option isn't set")]
    Symmetric,
}

/// A v1 format, and how it becomes the current one.
pub(crate) trait Upgrade: DeserializeOwned {
    type Output: SweetResource;

    fn upgrade(self, cx: &SweetContext) -> SweetResult<Self::Output>;
}

/// Whether `json` is HMLanguages JSON (the legacy format, from tonytools 1.x and HMLanguages)
/// rather than Sweet JSON, for any resource type: if it has a top-level `hash`.
/// Doesn't check that the rest is valid. Fails only if `json` isn't a JSON object.
///
/// [`SweetResource::from_json`] already upgrades HMLanguages JSON. This is for flagging outdated files
/// without parsing them.
pub fn is_hmlanguages_json(json: &str) -> SweetResult<bool> {
    #[derive(Deserialize)]
    struct Probe {
        hash: Option<IgnoredAny>,
    }

    Ok(serde_json::from_str::<Probe>(json)?.hash.is_some())
}

/// Parses `json` as the current format, or as v1 (upgraded, with a warning) if it has a top-level `hash`.
pub(crate) fn current_or_hmlanguages<L: Upgrade>(
    cx: &SweetContext,
    json: &str,
) -> SweetResult<L::Output> {
    if !is_hmlanguages_json(json)? {
        return Ok(serde_json::from_str(json)?);
    }

    let v1: L = serde_json::from_str(json).map_err(LegacyError::Json)?;
    let resource = v1.upgrade(cx)?;
    cx.warn(resource.id(), SweetWarning::LegacyJson);
    Ok(resource)
}

/// Puts `languages` in the language map's order, with unknown ones last. Only affects how the
/// upgraded file looks as rebuilding always writes in the language map's order.
fn sort_languages<V>(cx: &SweetContext, languages: &mut IndexMap<LanguageCode, V>) {
    let order = cx.languages();
    languages.sort_by_cached_key(|language, _| {
        order
            .iter()
            .position(|l| l == language)
            .unwrap_or(usize::MAX)
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use glacier_commons::game::GlacierGame;
    use glacier_commons::metadata::{LanguageCode, RuntimeID};
    use serde_json::{json, Value};

    use super::LegacyError;
    use crate::sweet::clng::CascadingLanguageDependencies;
    use crate::sweet::ditl::DialogSoundTemplateList;
    use crate::sweet::dlge::containers::{
        AudioRef, DialogContainer, FacialAnimation, LanguageValue,
    };
    use crate::sweet::dlge::SweetDialogEvent;
    use crate::sweet::hashlist::SweetHashList;
    use crate::sweet::locr::LocalizedTextResource;
    use crate::sweet::rtlv::{RuntimeLocalizedVideo, VideoLanguage};
    use crate::sweet::{
        retail_languages, SweetContext, SweetError, SweetOptions, SweetResource, SweetResult,
        SweetWarning,
    };

    const A: &str = "00000000000000A1";
    const B: &str = "00000000000000B2";
    const C: &str = "00000000000000C3";
    const D: &str = "00000000000000D4";

    fn lang(code: &str) -> LanguageCode {
        LanguageCode::try_from(code).unwrap()
    }

    fn id(hash: &str) -> RuntimeID {
        hash.parse().unwrap()
    }

    /// `T::from_json` with `game`'s retail languages, and the warnings it gave.
    fn parse<T: SweetResource>(
        game: GlacierGame,
        options: SweetOptions,
        json: Value,
    ) -> (SweetResult<T>, Vec<SweetWarning>) {
        let hash_list = SweetHashList::default();
        let warnings = Mutex::new(Vec::new());
        let sink = |_: RuntimeID, w: SweetWarning| warnings.lock().unwrap().push(w);
        let cx = SweetContext::new(&hash_list, game, retail_languages(game))
            .with_options(options)
            .with_warnings(&sink);

        let result = T::from_json(&cx, &json.to_string());
        (result, warnings.into_inner().unwrap())
    }

    fn upgrade<T: SweetResource>(json: Value) -> SweetResult<T> {
        let (result, warnings) = parse(GlacierGame::H3, SweetOptions::default(), json);
        if result.is_ok() {
            assert!(matches!(warnings[..], [SweetWarning::LegacyJson]));
        }
        result
    }

    /// A v1 WavFile with `languages` as given, and A/B as its default wav/ffx.
    fn v1_dlge(languages: Value) -> Value {
        json!({
            "hash": A, "DITL": B, "CLNG": C,
            "rootContainer": {
                "type": "WavFile", "wavName": "line", "soundtag": "In-world",
                "defaultWav": A, "defaultFfx": B,
                "languages": languages,
            },
        })
    }

    #[test]
    fn current_json_is_not_upgraded() {
        let json = json!({ "id": A, "soundtags": {} });
        let (result, warnings) =
            parse::<DialogSoundTemplateList>(GlacierGame::H3, SweetOptions::default(), json);
        assert!(result.is_ok());
        assert!(warnings.is_empty());
    }

    #[test]
    fn invalid_v1_json_says_why_it_was_read_as_v1() {
        let json = json!({ "hash": A, "id": A, "soundtags": {} });
        assert!(matches!(
            upgrade::<CascadingLanguageDependencies>(json),
            Err(SweetError::Legacy(LegacyError::Json(_)))
        ));
    }

    #[test]
    fn dlge_defaults_move_into_en() {
        let dlge: SweetDialogEvent = upgrade(v1_dlge(json!({
            "fr": { "wav": C, "ffx": D },
            "en": "Hello",
        })))
        .unwrap();

        let DialogContainer::WavFile(wav) = dlge.root else {
            panic!("root should be a WavFile");
        };
        // en is put back in language map order.
        assert_eq!(
            wav.languages.keys().collect::<Vec<_>>(),
            [&lang("en"), &lang("fr")]
        );
        assert_eq!(
            wav.languages[&lang("en")],
            LanguageValue::AudioRef(AudioRef {
                wav: Some(id(A)),
                wavs: None,
                anim: Some(FacialAnimation::Standard(id(B))),
                subtitles: Some("Hello".into()),
            })
        );
    }

    #[test]
    fn dlge_matching_default_is_fine() {
        let json = v1_dlge(json!({ "en": { "wav": A, "ffx": B, "subtitle": "Hello" } }));
        assert!(upgrade::<SweetDialogEvent>(json).is_ok());
    }

    #[test]
    fn dlge_conflicting_default_fails() {
        let json = v1_dlge(json!({ "en": { "wav": C, "ffx": B } }));
        assert!(matches!(
            upgrade::<SweetDialogEvent>(json),
            Err(SweetError::Legacy(LegacyError::ConflictingDefault {
                field: "defaultWav",
                ..
            }))
        ));
    }

    #[test]
    fn clng_bools_become_parents() {
        let clng: CascadingLanguageDependencies = upgrade(json!({
            "hash": A,
            "languages": { "xx": false, "en": false, "fr": true },
        }))
        .unwrap();

        assert_eq!(clng.parents[&lang("xx")], None);
        assert_eq!(clng.parents[&lang("en")], Some(lang("xx")));
        assert_eq!(clng.parents[&lang("fr")], Some(lang("en")));
    }

    #[test]
    fn rtlv_videos_and_subtitles_merge() {
        let rtlv: RuntimeLocalizedVideo = upgrade(json!({
            "hash": A,
            "videos": { "en": B },
            "subtitles": { "fr": "Bonjour", "en": "Hello" },
        }))
        .unwrap();

        assert_eq!(
            rtlv.languages[&lang("en")],
            VideoLanguage::Entry {
                video: id(B),
                subtitles: Some("Hello".into()),
            }
        );
        assert_eq!(
            rtlv.languages[&lang("fr")],
            VideoLanguage::Subtitles("Bonjour".into())
        );
    }

    #[test]
    fn locr_symmetric_needs_the_option() {
        let json = || json!({ "hash": A, "symmetric": true, "languages": {} });

        let (result, _) =
            parse::<LocalizedTextResource>(GlacierGame::H1, SweetOptions::default(), json());
        assert!(matches!(
            result,
            Err(SweetError::Legacy(LegacyError::Symmetric))
        ));

        let symmetric = SweetOptions {
            symmetric: true,
            ..Default::default()
        };
        let (result, _) = parse::<LocalizedTextResource>(GlacierGame::H1, symmetric, json());
        assert!(result.is_ok());
    }
}
