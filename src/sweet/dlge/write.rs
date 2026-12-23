use glacier_commons::{game::GlacierGame, metadata::LanguageCode};
use indexmap::IndexSet;

use super::containers::{
    AudioRef, DialogContainer, FacialAnimation, FacialAnimationType, LanguageValue, WavFile,
    WeightValue,
};
use super::{context::WriteCtx, error::SweetDialogEventError, raw};
use crate::sweet::hashlist::parse_hex;
use crate::sweet::{SweetError, SweetResult};
use crate::util::MetadataExt;

impl WeightValue {
    fn to_raw(&self) -> SweetResult<u32> {
        Ok(match self {
            Self::Hex(s) => u32::from_str_radix(s, 16)?,
            Self::Float(f) if (0.0..=1.0).contains(f) => (f * 0xFFFFFF as f64).round() as u32,
            Self::Float(f) => return Err(SweetDialogEventError::InvalidWeight(*f).into()),
        })
    }
}

/// The delay in microseconds. Anything negative, non-finite or too long for the file is
/// rejected, since casting would silently clamp it.
fn delay_to_raw(delay: Option<f64>) -> SweetResult<u32> {
    let Some(seconds) = delay else {
        return Ok(0);
    };

    let micros = (seconds * raw::DELAY_UNITS_PER_SECOND).round();
    match (0.0..=u32::MAX as f64).contains(&micros) {
        true => Ok(micros as u32),
        false => Err(SweetDialogEventError::InvalidDelay(seconds).into()),
    }
}

impl FacialAnimationType {
    fn to_u8(&self) -> u8 {
        match self {
            FacialAnimationType::FaceFX => 0x0,
            FacialAnimationType::Animation => 0x1,
        }
    }
}

fn build_anim(
    ctx: &mut WriteCtx,
    anim: Option<&FacialAnimation>,
    language: LanguageCode,
    knt: bool,
) -> SweetResult<raw::FacialAnimation> {
    // On KNT the animation type byte is always present. Default it to FaceFX.
    let default_type = knt.then_some(0x0);

    Ok(match anim {
        None => raw::FacialAnimation {
            animation_type: default_type,
            index: u32::MAX,
        },
        Some(FacialAnimation::Standard(id)) => raw::FacialAnimation {
            animation_type: default_type,
            index: ctx.metadata.add_weak_reference(*id, language)? as u32,
        },
        Some(FacialAnimation::Typed { r#type, id }) => raw::FacialAnimation {
            animation_type: knt.then(|| r#type.to_u8()),
            index: ctx.metadata.add_weak_reference(*id, language)? as u32,
        },
    })
}

fn build_language_entry(
    ctx: &mut WriteCtx,
    wav: &WavFile,
    language: LanguageCode,
    knt: bool,
    delay: Option<u32>,
) -> SweetResult<raw::LanguageEntry> {
    let (wav_indices, anim, subtitles) = match wav.languages.get(&language) {
        // No entry for this language: everything is absent.
        None => (vec![u32::MAX], build_anim(ctx, None, language, knt)?, None),
        // Subtitles-only entry: no audio, no facial animation.
        Some(LanguageValue::Subtitles(text)) => (
            vec![u32::MAX],
            build_anim(ctx, None, language, knt)?,
            Some(text.clone()),
        ),
        Some(LanguageValue::AudioRef(AudioRef {
            wav,
            wavs,
            anim,
            subtitles,
        })) => {
            // `wav` (single) and `wavs` (switched) are mutually exclusive.
            let indices = match (wav, wavs) {
                (Some(_), Some(_)) => {
                    return Err(SweetDialogEventError::AmbiguousWav(language).into())
                }
                (_, Some(wavs)) if !wavs.is_empty() => wavs
                    .iter()
                    .map(|w| Ok(ctx.metadata.add_weak_reference(*w, language)? as u32))
                    .collect::<SweetResult<Vec<_>>>()?,
                (Some(id), _) => vec![ctx.metadata.add_weak_reference(*id, language)? as u32],
                _ => vec![u32::MAX],
            };
            let anim = build_anim(ctx, anim.as_ref(), language, knt)?;
            (indices, anim, subtitles.clone())
        }
    };

    Ok(raw::LanguageEntry {
        delay,
        wav_indices,
        anim,
        subtitles,
    })
}

/// Every language a DLGE tree has data for, in the order they're first seen. Checked once per
/// resource, rather than per WavFile, so each unknown language is only reported once.
pub(super) fn tree_languages(root: &DialogContainer) -> IndexSet<LanguageCode> {
    let mut languages = IndexSet::new();
    root.iter().for_each(|c| {
        if let DialogContainer::WavFile(wav) = c {
            languages.extend(wav.languages.keys().copied())
        }
    });
    languages
}

/// How many wavs a language has: `wavs`' length, 1 for a `wav`, or 0 for no audio.
fn audio_count(value: &LanguageValue) -> usize {
    match value {
        LanguageValue::AudioRef(AudioRef {
            wavs: Some(wavs), ..
        }) => wavs.len(),
        LanguageValue::AudioRef(AudioRef { wav: Some(_), .. }) => 1,
        _ => 0,
    }
}

impl WavFile {
    /// Rejects what the game's format can't store, rather than silently dropping or defaulting it:
    /// - switch groups, `wavs`, and typed animations are KNT-only
    /// - KNT requires every animation to be typed.
    /// - A switch group's audio must be `wavs`, and `wavs` always need a switch group.
    fn check_format(&self, knt: bool) -> SweetResult<()> {
        let switched = self.switch_group.is_some();
        if !knt && switched {
            return Err(SweetDialogEventError::KntOnly("`switchGroup`").into());
        }

        for (&language, value) in &self.languages {
            let LanguageValue::AudioRef(audio) = value else {
                continue;
            };

            if audio.wavs.is_some() {
                if !knt {
                    return Err(SweetDialogEventError::KntOnly("`wavs`").into());
                }
                if !switched {
                    return Err(SweetDialogEventError::WavsWithoutSwitchGroup(language).into());
                }
            }
            if switched && audio.wav.is_some() {
                return Err(SweetDialogEventError::WavWithSwitchGroup(language).into());
            }

            match (&audio.anim, knt) {
                (Some(FacialAnimation::Typed { .. }), false) => {
                    return Err(SweetDialogEventError::KntOnly("an `anim` with a `type`").into())
                }
                (Some(FacialAnimation::Standard(_)), true) => {
                    return Err(SweetDialogEventError::UntypedAnimation(language).into())
                }
                _ => {}
            }
        }

        if switched && !self.has_audio() {
            return Err(SweetDialogEventError::SwitchGroupWithoutWavs.into());
        }

        Ok(())
    }

    /// The number of wavs per language: the same for every language with audio.
    /// Without a switch group that's 1 (or no audio at all, which also writes 1).
    fn wav_count(&self) -> SweetResult<u32> {
        let mut expected = None;
        for (&language, value) in &self.languages {
            let found = audio_count(value);
            if found == 0 {
                continue;
            }
            match expected {
                None => expected = Some(found),
                Some(expected) if expected != found => {
                    return Err(SweetDialogEventError::WavCountMismatch {
                        language,
                        expected,
                        found,
                    }
                    .into())
                }
                Some(_) => {}
            }
        }
        Ok(expected.unwrap_or(1) as u32)
    }

    /// Whether any language has at least one wav.
    pub(super) fn has_audio(&self) -> bool {
        self.languages.values().any(|value| audio_count(value) > 0)
    }

    fn to_raw(&self, ctx: &mut WriteCtx) -> SweetResult<raw::WavFile> {
        let knt = ctx.cx.game() == GlacierGame::FL;
        self.check_format(knt)?;

        // [KNT+] Wwise Switches can allow dialog events to have multiple wav files.
        let wav_count = self.wav_count()?;

        let switch_group = self
            .switch_group
            .as_ref()
            .map(|sd| -> SweetResult<_> {
                Ok(raw::SwitchGroupData {
                    switch_index: ctx.metadata.add_install_reference(sd.id)? as u32,
                    wav_count,
                    default_hash: ctx.resolve_switch(&sd.default),
                })
            })
            .transpose()?;

        let tag_hash = ctx.resolve_soundtag(&self.soundtag);
        let wav_hash =
            parse_hex(&self.name).unwrap_or_else(|| crc32fast::hash(self.name.as_bytes()));

        // H2016 repeats the delay before every language. Later games store it once.
        let delay = delay_to_raw(self.delay)?;
        let per_language = ctx.cx.game() == GlacierGame::H1;

        let mut languages = Vec::with_capacity(ctx.cx.languages().len());
        for language in ctx.cx.languages() {
            let entry_delay = per_language.then_some(delay);
            languages.push(build_language_entry(
                ctx,
                self,
                *language,
                knt,
                entry_delay,
            )?);
        }

        Ok(raw::WavFile {
            switch_group,
            tag_hash,
            wav_hash,
            delay: (!per_language).then_some(delay),
            wav_count,
            languages,
        })
    }
}

/// Recursively converts a `DialogContainer` tree into a flat list of raw containers.
///
/// Containers are appended in post-order (children before their parent) so that
/// every reference points at an already-written container.
struct RawBuilder<'a, 'b> {
    ctx: &'b mut WriteCtx<'a>,
    containers: Vec<raw::TypedContainer>,
    indices: raw::IndexCounter,
}

impl RawBuilder<'_, '_> {
    fn process(&mut self, node: &DialogContainer) -> SweetResult<raw::TypedIndex> {
        let container = match node {
            DialogContainer::WavFile(wav) => {
                let raw = wav.to_raw(self.ctx).map_err(|e| {
                    SweetError::from(SweetDialogEventError::WavFile {
                        name: wav.name.clone(),
                        source: Box::new(e),
                    })
                })?;

                raw::TypedContainer::WavFile(raw)
            }
            DialogContainer::Random(random) => {
                let mut metadata = Vec::with_capacity(random.containers.len());
                for child in &random.containers {
                    let child_ref = self.process(child)?;
                    let weight = child
                        .weight()
                        .ok_or(SweetDialogEventError::MissingWeight)?
                        .to_raw()?;
                    metadata.push(raw::Metadata {
                        type_index: child_ref,
                        hashes: vec![weight],
                    });
                }

                raw::TypedContainer::Random(raw::Container {
                    group_hash: 0,
                    default_hash: 0,
                    metadata,
                })
            }
            DialogContainer::Switch(switch) => {
                let group_hash = self.ctx.resolve_switch(&switch.key);
                let default_hash = self.ctx.resolve_switch(&switch.default);
                let mut metadata = Vec::with_capacity(switch.containers.len());
                for child in &switch.containers {
                    let child_ref = self.process(child)?;
                    let hashes = child
                        .cases()
                        .ok_or(SweetDialogEventError::MissingCases)?
                        .iter()
                        .map(|case| self.ctx.resolve_switch(case))
                        .collect();
                    metadata.push(raw::Metadata {
                        type_index: child_ref,
                        hashes,
                    });
                }

                raw::TypedContainer::Switch(raw::Container {
                    group_hash,
                    default_hash,
                    metadata,
                })
            }
            DialogContainer::Sequence(sequence) => {
                let mut metadata = Vec::with_capacity(sequence.containers.len());
                for child in &sequence.containers {
                    let child_ref = self.process(child)?;
                    metadata.push(raw::Metadata {
                        type_index: child_ref,
                        hashes: vec![],
                    });
                }

                raw::TypedContainer::Sequence(raw::Container {
                    group_hash: 0,
                    default_hash: 0,
                    metadata,
                })
            }
        };

        let index = self.indices.next(&container)?;
        self.containers.push(container);
        Ok(index)
    }
}

/// Converts the "generic" `DialogContainer` into a flat, typed container list with its packed root reference (`type << 12 | index`).
///
/// Containers are emitted in a post-order DFS of the tree, which assigns each container its index.
/// This doesn't always match the original game files, but they're ordered in some way we don't know.
/// While we could store it in some way, there's no point as they are semantically equal.
pub(super) fn build_raw_containers(
    ctx: &mut WriteCtx,
    root: &DialogContainer,
) -> SweetResult<(Vec<raw::TypedContainer>, raw::TypedIndex)> {
    let mut builder = RawBuilder {
        ctx,
        containers: Vec::new(),
        indices: raw::IndexCounter::default(),
    };
    let root = builder.process(root)?;
    Ok((builder.containers, root))
}
