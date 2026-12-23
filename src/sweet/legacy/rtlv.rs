use glacier_commons::metadata::{LanguageCode, RuntimeID};
use indexmap::IndexMap;
use serde::Deserialize;

use super::{sort_languages, Upgrade};
use crate::sweet::rtlv::{RuntimeLocalizedVideo, VideoLanguage};
use crate::sweet::{SweetContext, SweetResource, SweetResult};

/// v1 kept videos and subtitles in separate maps.
/// `langmap` is ignored, the caller's language map is used instead.
#[derive(Deserialize)]
pub(crate) struct RtlvJson {
    hash: RuntimeID,
    videos: IndexMap<LanguageCode, RuntimeID>,
    subtitles: IndexMap<LanguageCode, String>,
}

impl Upgrade for RtlvJson {
    type Output = RuntimeLocalizedVideo;

    fn upgrade(self, cx: &SweetContext) -> SweetResult<Self::Output> {
        let mut subtitles = self.subtitles;
        let mut languages: IndexMap<_, _> = self
            .videos
            .into_iter()
            .map(|(language, video)| {
                let subtitles = subtitles.shift_remove(&language);
                (language, VideoLanguage::Entry { video, subtitles })
            })
            .collect();
        languages.extend(
            subtitles
                .into_iter()
                .map(|(language, text)| (language, VideoLanguage::Subtitles(text))),
        );
        sort_languages(cx, &mut languages);

        Ok(RuntimeLocalizedVideo {
            schema: Some(Self::Output::SCHEMA.into()),
            id: self.hash,
            languages,
        })
    }
}
