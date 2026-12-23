use glacier_commons::game::GlacierGame;
use glacier_commons::metadata::{LanguageCode, RuntimeID};
use indexmap::IndexMap;
use serde::Deserialize;

use super::{LegacyError, Upgrade};
use crate::sweet::locr::LocalizedTextResource;
use crate::sweet::{SweetContext, SweetResource, SweetResult};

#[derive(Deserialize)]
pub(crate) struct LocrJson {
    hash: RuntimeID,
    symmetric: Option<bool>,
    languages: IndexMap<LanguageCode, IndexMap<String, String>>,
}

impl Upgrade for LocrJson {
    type Output = LocalizedTextResource;

    fn upgrade(self, cx: &SweetContext) -> SweetResult<Self::Output> {
        // v1 used the symmetric cipher on H2016 if the file or the caller asked for it.
        // Now only the caller can, so a file that asks must be rebuilt with the option set.
        // (Other games ignored it, as they still do).
        if self.symmetric == Some(true) && cx.game() == GlacierGame::H1 && !cx.symmetric() {
            return Err(LegacyError::Symmetric.into());
        }

        Ok(LocalizedTextResource {
            schema: Some(Self::Output::SCHEMA.into()),
            id: self.hash,
            // v1 always wrote 0 here.
            load_all_languages: false,
            languages: self.languages,
        })
    }
}
