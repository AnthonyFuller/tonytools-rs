use glacier_commons::metadata::RuntimeID;
use indexmap::IndexMap;
use serde::Deserialize;

use super::Upgrade;
use crate::sweet::ditl::DialogSoundTemplateList;
use crate::sweet::{SweetContext, SweetResource, SweetResult};

/// The same as the current format, apart from `hash`.
#[derive(Deserialize)]
pub(crate) struct DitlJson {
    hash: RuntimeID,
    soundtags: IndexMap<String, RuntimeID>,
}

impl Upgrade for DitlJson {
    type Output = DialogSoundTemplateList;

    fn upgrade(self, _cx: &SweetContext) -> SweetResult<Self::Output> {
        Ok(DialogSoundTemplateList {
            schema: Some(Self::Output::SCHEMA.into()),
            id: self.hash,
            soundtags: self.soundtags,
        })
    }
}
