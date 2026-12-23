use glacier_commons::game::GlacierGame;
use glacier_commons::metadata::{LanguageCode, RuntimeID};
use indexmap::IndexMap;
use serde::Deserialize;

use super::{sort_languages, LegacyError, Upgrade};
use crate::sweet::dlge::containers::{
    self as v2, AudioRef, FacialAnimation, LanguageValue, WeightValue,
};
use crate::sweet::dlge::SweetDialogEvent;
use crate::sweet::{SweetContext, SweetResource, SweetResult};

/// v1 never properly supported DLGE files from 007 First Light,
/// so there are no switch groups, `wavs`, or typed animations.
/// Delays were added as part of the v2 format, so they did not exist before.
/// It's `langmap` key is ignored, the caller's language map is used instead.
#[derive(Deserialize)]
pub(crate) struct DlgeJson {
    hash: RuntimeID,
    #[serde(rename = "DITL")]
    ditl: RuntimeID,
    #[serde(rename = "CLNG")]
    clng: RuntimeID,
    #[serde(rename = "rootContainer")]
    root: Container,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Container {
    WavFile(WavFile),
    Random(Random),
    Switch(Switch),
    Sequence(Sequence),
}

#[derive(Deserialize)]
struct WavFile {
    #[serde(rename = "wavName")]
    wav_name: String,
    cases: Option<Vec<String>>,
    weight: Option<WeightValue>,
    soundtag: String,
    /// en's audio, kept out of `languages`.
    #[serde(rename = "defaultWav")]
    default_wav: Option<RuntimeID>,
    #[serde(rename = "defaultFfx")]
    default_ffx: Option<RuntimeID>,
    languages: IndexMap<LanguageCode, Language>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Language {
    Subtitle(String),
    Audio {
        wav: RuntimeID,
        ffx: RuntimeID,
        subtitle: Option<String>,
    },
}

#[derive(Deserialize)]
struct Random {
    cases: Option<Vec<String>>,
    containers: Vec<Container>,
}

#[derive(Deserialize)]
struct Switch {
    #[serde(rename = "switchKey")]
    switch_key: String,
    default: String,
    containers: Vec<Container>,
}

#[derive(Deserialize)]
struct Sequence {
    containers: Vec<Container>,
}

impl Upgrade for DlgeJson {
    type Output = SweetDialogEvent;

    fn upgrade(self, cx: &SweetContext) -> SweetResult<Self::Output> {
        if cx.game() == GlacierGame::FL {
            return Err(LegacyError::KntDialogEvent.into());
        }

        Ok(SweetDialogEvent {
            schema: Some(Self::Output::SCHEMA.into()),
            id: self.hash,
            ditl: self.ditl,
            clng: self.clng,
            root: self.root.upgrade(cx)?,
        })
    }
}

impl Container {
    fn upgrade(self, cx: &SweetContext) -> SweetResult<v2::DialogContainer> {
        Ok(match self {
            Container::WavFile(wav) => wav.upgrade(cx)?.into(),
            Container::Random(random) => v2::Random {
                cases: random.cases,
                weight: None,
                containers: upgrade_all(random.containers, cx)?,
            }
            .into(),
            Container::Switch(switch) => v2::Switch {
                key: switch.switch_key,
                default: switch.default,
                cases: None,
                weight: None,
                containers: upgrade_all(switch.containers, cx)?,
            }
            .into(),
            Container::Sequence(sequence) => v2::Sequence {
                cases: None,
                weight: None,
                containers: upgrade_all(sequence.containers, cx)?,
            }
            .into(),
        })
    }
}

fn upgrade_all(
    containers: Vec<Container>,
    cx: &SweetContext,
) -> SweetResult<Vec<v2::DialogContainer>> {
    containers.into_iter().map(|c| c.upgrade(cx)).collect()
}

impl WavFile {
    fn upgrade(self, cx: &SweetContext) -> SweetResult<v2::WavFile> {
        let mut languages: IndexMap<_, LanguageValue> = self
            .languages
            .into_iter()
            .map(|(language, value)| (language, value.into()))
            .collect();

        // v1 kept en's audio in `defaultWav`/`defaultFfx`, so move it into en's entry.
        // Technically, v1 users could specify the default language and that would be used for the
        // `default<Wav/Ffx>` keys, but in practice this was never done.
        if self.default_wav.is_some() || self.default_ffx.is_some() {
            let en = LanguageCode::try_from("en").expect("valid language code");
            let audio = match languages.shift_remove(&en) {
                Some(LanguageValue::AudioRef(audio)) => audio,
                Some(LanguageValue::Subtitles(text)) => audio_ref(None, None, Some(text)),
                None => audio_ref(None, None, None),
            };
            let wav = merge_default(&self.wav_name, "defaultWav", self.default_wav, audio.wav)?;
            let anim = merge_default(
                &self.wav_name,
                "defaultFfx",
                self.default_ffx.map(FacialAnimation::Standard),
                audio.anim,
            )?;

            languages.insert(en, LanguageValue::AudioRef(AudioRef { wav, anim, ..audio }));
            sort_languages(cx, &mut languages);
        }

        Ok(v2::WavFile {
            name: self.wav_name,
            cases: self.cases,
            weight: self.weight,
            soundtag: self.soundtag,
            switch_group: None,
            delay: None,
            languages,
        })
    }
}

impl From<Language> for LanguageValue {
    fn from(value: Language) -> Self {
        match value {
            Language::Subtitle(text) => LanguageValue::Subtitles(text),
            Language::Audio { wav, ffx, subtitle } => LanguageValue::AudioRef(audio_ref(
                Some(wav),
                Some(FacialAnimation::Standard(ffx)),
                subtitle,
            )),
        }
    }
}

fn audio_ref(
    wav: Option<RuntimeID>,
    anim: Option<FacialAnimation>,
    subtitles: Option<String>,
) -> AudioRef {
    AudioRef {
        wav,
        wavs: None,
        anim,
        subtitles,
    }
}

/// A v1 default and en's own value for the same field.
/// Only passes if exactly one is set, or they both agree.
fn merge_default<T: PartialEq>(
    wav: &str,
    field: &'static str,
    default: Option<T>,
    own: Option<T>,
) -> Result<Option<T>, LegacyError> {
    match (default, own) {
        (Some(default), Some(own)) if default != own => Err(LegacyError::ConflictingDefault {
            wav: wav.into(),
            field,
        }),
        (default, own) => Ok(default.or(own)),
    }
}
