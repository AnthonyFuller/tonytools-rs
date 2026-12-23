use glacier_commons::metadata::{LanguageCode, RuntimeID};
use indexmap::IndexMap;
use serde::Deserialize;

use super::{LegacyError, Upgrade};
use crate::sweet::clng::CascadingLanguageDependencies;
use crate::sweet::{SweetContext, SweetResource, SweetResult};

#[derive(Deserialize)]
pub(crate) struct ClngJson {
    hash: RuntimeID,
    /// Each language's parent, as the index of the first (`false`) or second (`true`) language
    /// in the language map. This is always `xx` and `en`.
    languages: IndexMap<LanguageCode, bool>,
}

impl Upgrade for ClngJson {
    type Output = CascadingLanguageDependencies;

    fn upgrade(self, cx: &SweetContext) -> SweetResult<Self::Output> {
        let parents = self
            .languages
            .into_iter()
            .map(|(language, parent)| {
                let index = parent as usize;
                let &parent = cx
                    .languages()
                    .get(index)
                    .ok_or(LegacyError::ParentOutOfRange { language, index })?;
                // A language that's its own parent has none.
                Ok((language, (parent != language).then_some(parent)))
            })
            .collect::<SweetResult<_>>()?;

        Ok(CascadingLanguageDependencies {
            schema: Some(Self::Output::SCHEMA.into()),
            id: self.hash,
            parents,
        })
    }
}
