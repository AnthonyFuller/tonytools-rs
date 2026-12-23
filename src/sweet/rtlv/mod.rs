use std::collections::HashMap;

use glacier_commons::{
    metadata::{LanguageCode, ResourceMetadata, ResourceType, RuntimeID},
    resource_type,
};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};

use crate::sweet::{
    legacy, Rebuilt, SweetContext, SweetError, SweetResource, SweetResult, SweetWarning,
};
use crate::util::{new_metadata, MetadataExt};
use raw::Rtlv;

mod raw;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct RuntimeLocalizedVideo {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: RuntimeID,
    pub languages: IndexMap<LanguageCode, VideoLanguage>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "expected a subtitle string, or an object with `video` and optionally `subtitles`"
)]
pub enum VideoLanguage {
    Subtitles(String),
    Entry {
        video: RuntimeID,
        #[serde(skip_serializing_if = "Option::is_none")]
        subtitles: Option<String>,
    },
}

impl SweetResource for RuntimeLocalizedVideo {
    const RESOURCE_TYPE: ResourceType = resource_type!("RTLV");
    const SCHEMA: &'static str =
        "https://tonytools.win/schemas/sweet/runtimelocalizedvideo.schema.json";

    fn id(&self) -> RuntimeID {
        self.id
    }

    fn from_json(cx: &SweetContext, json: &str) -> SweetResult<Self> {
        legacy::current_or_hmlanguages::<legacy::RtlvJson>(cx, json)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self> {
        let rtlv = Rtlv::read(data, cx)?;

        // Each language list is paired with its values, so if they mismatch, it's a broken file
        if rtlv.video_languages.len() != rtlv.video_rids.len()
            || rtlv.subtitle_languages.len() != rtlv.subtitles.len()
        {
            return Err(SweetError::Malformed("language and value counts mismatch"));
        }

        // A set, so a language with both a video and subtitles is only reported once.
        let present: IndexSet<_> = rtlv
            .video_languages
            .iter()
            .chain(&rtlv.subtitle_languages)
            .copied()
            .collect();
        cx.check_languages(metadata.id, &present)?;

        let mut videos: HashMap<_, _> = rtlv
            .video_languages
            .into_iter()
            .zip(rtlv.video_rids)
            .collect();
        let mut subtitles: HashMap<_, _> = rtlv
            .subtitle_languages
            .into_iter()
            .zip(rtlv.subtitles)
            .collect();

        let mut languages = IndexMap::new();
        for lang in cx.languages() {
            let entry = match (videos.remove(lang), subtitles.remove(lang)) {
                (Some(video), subtitles) => VideoLanguage::Entry { video, subtitles },
                (None, Some(subtitles)) => VideoLanguage::Subtitles(subtitles),
                (None, None) => continue,
            };

            if let VideoLanguage::Entry { video, .. } = entry {
                if !metadata.references.iter().any(|r| r.id == video) {
                    let language = *lang;
                    cx.warn(
                        metadata.id,
                        SweetWarning::UnreferencedVideo { language, video },
                    );
                }
            }

            languages.insert(*lang, entry);
        }

        Ok(RuntimeLocalizedVideo {
            schema: Some(Self::SCHEMA.into()),
            id: metadata.id,
            languages,
        })
    }

    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt> {
        let mut metadata = new_metadata(self);
        let mut rtlv = Rtlv::default();

        cx.check_languages(self.id, self.languages.keys())?;

        for lang in cx.languages() {
            match self.languages.get(lang) {
                Some(VideoLanguage::Entry { video, subtitles }) => {
                    metadata.add_weak_reference(*video, *lang)?;
                    rtlv.video_languages.push(*lang);
                    rtlv.video_rids.push(*video);

                    if let Some(subtitles) = subtitles {
                        rtlv.subtitle_languages.push(*lang);
                        rtlv.subtitles.push(subtitles.clone());
                    }
                }
                Some(VideoLanguage::Subtitles(subtitles)) => {
                    rtlv.subtitle_languages.push(*lang);
                    rtlv.subtitles.push(subtitles.clone());
                }
                None => {}
            }
        }

        if rtlv.video_rids.is_empty() {
            return Err(SweetError::NoVideos);
        }

        let file = rtlv.serialize(cx)?;
        Ok(Rebuilt {
            meta: metadata,
            file,
        })
    }
}
