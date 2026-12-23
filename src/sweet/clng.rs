use glacier_commons::{
    metadata::{LanguageCode, ResourceMetadata, ResourceType, RuntimeID},
    resource_type,
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::sweet::{
    legacy, Rebuilt, SweetContext, SweetError, SweetResource, SweetResult, SweetWarning,
};
use crate::util::new_metadata;

/// Which language each language falls back to.
///
/// The file is one byte per language, in the game's language order, holding the index of that
/// language's parent. A language that points at itself has no parent (in retail, only ever `xx`).
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct CascadingLanguageDependencies {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub id: RuntimeID,
    /// Every language's parent, or `None` for a root.
    pub parents: IndexMap<LanguageCode, Option<LanguageCode>>,
}

impl SweetResource for CascadingLanguageDependencies {
    const RESOURCE_TYPE: ResourceType = resource_type!("CLNG");
    const SCHEMA: &'static str =
        "https://tonytools.win/schemas/sweet/cascadinglanguagedependencies.schema.json";

    fn id(&self) -> RuntimeID {
        self.id
    }

    fn from_json(cx: &SweetContext, json: &str) -> SweetResult<Self> {
        legacy::current_or_hmlanguages::<legacy::ClngJson>(cx, json)
    }

    fn convert(cx: &SweetContext, data: &[u8], metadata: &ResourceMetadata) -> SweetResult<Self> {
        let all_languages = cx.languages();
        let cx = &cx.for_language_count(metadata.id, data.len())?;
        let languages = cx.languages();

        for &language in &all_languages[languages.len()..] {
            cx.warn(metadata.id, SweetWarning::MissingParent { language });
        }

        let parents = languages
            .iter()
            .zip(data)
            .enumerate()
            .map(|(index, (&lang, &parent))| {
                let parent = match parent as usize {
                    p if p == index => None,
                    p => Some(
                        *languages
                            .get(p)
                            .ok_or(SweetError::Malformed("parent language index out of range"))?,
                    ),
                };
                Ok((lang, parent))
            })
            .collect::<SweetResult<_>>()?;

        Ok(Self {
            schema: Some(Self::SCHEMA.into()),
            id: metadata.id,
            parents,
        })
    }

    fn rebuild(&self, cx: &SweetContext) -> SweetResult<Rebuilt> {
        let languages = cx.languages();

        cx.check_languages(self.id, self.parents.keys())?;
        // A parent has to be written as an index, so it must exist even when dropping languages.
        cx.require_languages(
            self.parents
                .iter()
                .filter(|(lang, _)| languages.contains(lang))
                .filter_map(|(_, parent)| parent.as_ref()),
        )?;

        let index_of = |lang: LanguageCode| {
            languages
                .iter()
                .position(|&l| l == lang)
                .expect("checked above") as u8
        };

        // One byte per language, written in the game's order, holding its parent's index, or its own if it is a root.
        let file = languages
            .iter()
            .enumerate()
            .map(|(index, &lang)| match self.parents.get(&lang) {
                None => Err(SweetError::MissingLanguage(lang)),
                Some(None) => Ok(index as u8),
                Some(&Some(parent)) => Ok(index_of(parent)),
            })
            .collect::<SweetResult<Vec<u8>>>()?;

        Ok(Rebuilt {
            meta: new_metadata(self),
            file,
        })
    }
}
