use glacier_commons::metadata::{LanguageCode, RuntimeID};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::sweet::SweetError;

#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WavFile {
    pub name: String,
    pub cases: Option<Vec<String>>,
    pub weight: Option<WeightValue>,
    pub soundtag: String,
    #[serde(rename = "switchGroup")]
    pub switch_group: Option<SwitchGroup>,
    /// Seconds between the event triggering and the line playing. Omitted when there's none.
    pub delay: Option<f64>,
    pub languages: IndexMap<LanguageCode, LanguageValue>,
}

#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Random {
    pub cases: Option<Vec<String>>,
    pub weight: Option<WeightValue>,
    pub containers: Vec<DialogContainer>,
}

#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Switch {
    pub key: String,
    pub default: String,
    pub cases: Option<Vec<String>>,
    pub weight: Option<WeightValue>,
    pub containers: Vec<DialogContainer>,
}

#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Sequence {
    pub cases: Option<Vec<String>>,
    pub weight: Option<WeightValue>,
    pub containers: Vec<DialogContainer>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum DialogContainer {
    WavFile(WavFile),
    Random(Random),
    Switch(Switch),
    Sequence(Sequence),
}

impl From<WavFile> for DialogContainer {
    fn from(v: WavFile) -> Self {
        DialogContainer::WavFile(v)
    }
}

impl From<Random> for DialogContainer {
    fn from(v: Random) -> Self {
        DialogContainer::Random(v)
    }
}

impl From<Switch> for DialogContainer {
    fn from(v: Switch) -> Self {
        DialogContainer::Switch(v)
    }
}

impl From<Sequence> for DialogContainer {
    fn from(v: Sequence) -> Self {
        DialogContainer::Sequence(v)
    }
}

impl DialogContainer {
    /// The containers directly inside this one (empty for a `WavFile`).
    pub fn children(&self) -> &[DialogContainer] {
        match self {
            Self::WavFile(_) => &[],
            DialogContainer::Random(c) => &c.containers,
            DialogContainer::Switch(c) => &c.containers,
            DialogContainer::Sequence(c) => &c.containers,
        }
    }

    /// This container and every container inside it, depth-first, in file order.
    pub fn iter(&self) -> Containers<'_> {
        Containers { stack: vec![self] }
    }

    /// The container's weight within a Random, if it has one.
    pub fn weight(&self) -> Option<&WeightValue> {
        match self {
            DialogContainer::WavFile(c) => c.weight.as_ref(),
            DialogContainer::Random(c) => c.weight.as_ref(),
            DialogContainer::Switch(c) => c.weight.as_ref(),
            DialogContainer::Sequence(c) => c.weight.as_ref(),
        }
    }

    /// Set the container's weight for when it is within a Random.
    pub fn set_weight(&mut self, weight: Option<WeightValue>) {
        match self {
            DialogContainer::WavFile(c) => c.weight = weight,
            DialogContainer::Random(c) => c.weight = weight,
            DialogContainer::Switch(c) => c.weight = weight,
            DialogContainer::Sequence(c) => c.weight = weight,
        }
    }

    /// The switch cases this container plays for, if any.
    pub fn cases(&self) -> Option<&[String]> {
        match self {
            DialogContainer::WavFile(c) => c.cases.as_deref(),
            DialogContainer::Random(c) => c.cases.as_deref(),
            DialogContainer::Switch(c) => c.cases.as_deref(),
            DialogContainer::Sequence(c) => c.cases.as_deref(),
        }
    }

    /// Set the container's cases for when it is within a Switch.
    pub fn set_cases(&mut self, cases: Option<Vec<String>>) {
        match self {
            DialogContainer::WavFile(c) => c.cases = cases,
            DialogContainer::Random(c) => c.cases = cases,
            DialogContainer::Switch(c) => c.cases = cases,
            DialogContainer::Sequence(c) => c.cases = cases,
        }
    }
}

/// See [`DialogContainer::iter`]
pub struct Containers<'a> {
    stack: Vec<&'a DialogContainer>,
}

impl<'a> Iterator for Containers<'a> {
    type Item = &'a DialogContainer;

    fn next(&mut self) -> Option<Self::Item> {
        let next = self.stack.pop()?;
        // Pushed in reverse, so the first child comes out next.
        self.stack.extend(next.children().iter().rev());
        Some(next)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SwitchGroup {
    pub id: RuntimeID,
    pub default: String,
}

#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AudioRef {
    // A single wav file. Mutually exclusive with `wavs`.
    pub wav: Option<RuntimeID>,
    // WavFile containers can have more than one wav file because of Wwise Switch Groups.
    pub wavs: Option<Vec<RuntimeID>>,
    pub anim: Option<FacialAnimation>,
    pub subtitles: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(
    untagged,
    expecting = "expected a subtitle string, or an object with only `wav`/`wavs`, `anim`, and `subtitles`"
)]
pub enum LanguageValue {
    AudioRef(AudioRef),
    Subtitles(String),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum WeightValue {
    Hex(String),
    Float(f64),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum FacialAnimationType {
    FaceFX,
    Animation,
}

impl TryFrom<u8> for FacialAnimationType {
    type Error = SweetError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x0 => Ok(Self::FaceFX),
            0x1 => Ok(Self::Animation),
            _ => Err(SweetError::Malformed("unknown facial animation type")),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum FacialAnimation {
    Standard(RuntimeID),
    Typed {
        r#type: FacialAnimationType,
        id: RuntimeID,
    },
}
