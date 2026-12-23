use glacier_commons::metadata::LanguageCode;
use thiserror::Error;

use crate::sweet::SweetError;

#[derive(Debug, Error)]
pub enum SweetDialogEventError {
    #[error("container {0:#06X} is missing or was referenced more than once")]
    BadContainerRef(u16),

    #[error("too many containers (max 4096 WavFiles, and 4096 of all other types combined)")]
    TooManyContainers,

    #[error("container {0:#06X} can't be reached from the root")]
    UnreachableContainer(u16),

    #[error("containers are nested more than {0} deep")]
    TooDeep(usize),

    #[error("a Random container's child has no weight")]
    MissingWeight,

    #[error("weight {0} is out of range [0, 1]")]
    InvalidWeight(f64),

    #[error("a Switch container's child has no cases")]
    MissingCases,

    #[error("language '{0}' has both `wav` and `wavs`")]
    AmbiguousWav(LanguageCode),

    /// WavFile switch groups were introduced in KNT.
    #[error("{0} is only supported by 007 First Light")]
    KntOnly(&'static str),

    /// KNT+ stores every facial animation's type, so it must be given.
    #[error("language '{0}' has an `anim` without a `type`, which 007 First Light requires")]
    UntypedAnimation(LanguageCode),

    #[error("language '{0}' has `wavs`, but the WavFile has no `switchGroup`")]
    WavsWithoutSwitchGroup(LanguageCode),

    #[error("language '{0}' has `wav`, but a WavFile with a `switchGroup` needs `wavs`")]
    WavWithSwitchGroup(LanguageCode),

    #[error("the WavFile has a `switchGroup`, but no language has `wavs`")]
    SwitchGroupWithoutWavs,

    /// Every language with audio must have the same number of wavs.
    /// The file stores the count once per WavFile.
    #[error("language '{language}' has {found} wav(s), but other languages have {expected}")]
    WavCountMismatch {
        language: LanguageCode,
        expected: usize,
        found: usize,
    },

    #[error(
        "languages have different delays (H2016 stores one per language, but they must match)"
    )]
    InconsistentDelay,

    #[error("delay {0} is out of range (0 to 4294.967295 seconds)")]
    InvalidDelay(f64),

    /// The (generic) container an error happened in, so tree errors say where they are.
    #[error("in container {index:#06X}")]
    Container {
        index: u16,
        #[source]
        source: Box<SweetError>,
    },

    /// The WavFile container an error happened in, by name.
    #[error("in WavFile '{name}'")]
    WavFile {
        name: String,
        #[source]
        source: Box<SweetError>,
    },
}
