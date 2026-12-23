use std::sync::LazyLock;

use glacier_commons::metadata::RuntimeID;
use indexmap::IndexMap;
use regex_lite::Regex;

use super::containers::{
    AudioRef, DialogContainer, FacialAnimation, LanguageValue, Random, Sequence, Switch,
    SwitchGroup, WavFile, WeightValue,
};
use super::{context::ReadCtx, error::SweetDialogEventError, raw};
use crate::sweet::hashlist::parse_hex;
use crate::sweet::{SweetError, SweetResult};

/// How deep containers can nest.
/// JSON has to stay under serde_json's limit of 128 levels (each container uses 2).
const MAX_DEPTH: usize = 32;

static RE_FILENAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([^/\]]+)\.(?:wav|animset)").unwrap());

/// The WavFile's name from a wav/animset path, if it hashes to `wav_hash`.
///
/// A name that is itself valid hex is rejected. Otherwise when rebuilt, it would
/// be parsed as the hash instead of hashed.
fn get_name(rid: RuntimeID, wav_hash: u32) -> Option<String> {
    let path = rid.get_path()?;
    let name = &RE_FILENAME.captures(&path)?[1];
    (crc32fast::hash(name.as_bytes()) == wav_hash && parse_hex(name).is_none())
        .then(|| name.to_owned())
}

/// The WavFile's delay in microseconds.
/// H2016 repeats it before every language, so it's checked to be the same in each.
/// All other games store it once.
fn raw_delay(raw: &raw::WavFile) -> SweetResult<u32> {
    if let Some(delay) = raw.delay {
        return Ok(delay);
    }

    let mut delays = raw.languages.iter().map(|l| l.delay.unwrap_or(0));
    let first = delays.next().unwrap_or(0);
    match delays.all(|d| d == first) {
        true => Ok(first),
        false => Err(SweetDialogEventError::InconsistentDelay.into()),
    }
}

impl WavFile {
    fn from_raw(ctx: &ReadCtx, raw: raw::WavFile) -> SweetResult<Self> {
        let delay = match raw_delay(&raw)? {
            0 => None,
            micros => Some(micros as f64 / raw::DELAY_UNITS_PER_SECOND),
        };

        let switch_group = raw
            .switch_group
            .map(|sd| -> SweetResult<_> {
                Ok(SwitchGroup {
                    id: ctx.reference(sd.switch_index)?,
                    default: ctx.resolve_switch(sd.default_hash),
                })
            })
            .transpose()?;

        let mut wav = Self {
            name: format!("{:08X}", raw.wav_hash),
            cases: None,
            weight: None,
            soundtag: ctx.resolve_soundtag(raw.tag_hash),
            switch_group,
            delay,
            languages: IndexMap::new(),
        };

        for (language, lang_entry) in ctx.cx.languages().iter().zip(raw.languages) {
            let subtitles = lang_entry.subtitles;
            let has_audio = match lang_entry.wav_indices[..] {
                [u32::MAX] => false,
                [.., u32::MAX] => {
                    return Err(SweetError::Malformed(
                        "a language only has some of its switch group's wavs",
                    ))
                }
                _ => true,
            };

            let anim = if lang_entry.anim.index != u32::MAX {
                let anim_rid = ctx.reference(lang_entry.anim.index)?;

                Some(match lang_entry.anim.animation_type {
                    Some(ty) => FacialAnimation::Typed {
                        r#type: ty.try_into()?,
                        id: anim_rid,
                    },
                    None => FacialAnimation::Standard(anim_rid),
                })
            } else {
                None
            };

            let lang_value = if wav.switch_group.is_some() && has_audio {
                // Switched audio: one wav reference per switch case.
                let wavs = lang_entry
                    .wav_indices
                    .iter()
                    .map(|&i| ctx.reference(i))
                    .collect::<SweetResult<Vec<_>>>()?;
                Some(LanguageValue::AudioRef(AudioRef {
                    wav: None,
                    wavs: Some(wavs),
                    anim,
                    subtitles,
                }))
            } else if has_audio || anim.is_some() {
                // Audio reference: a wav and/or a facial animation, optionally subtitled.
                let wav = match lang_entry.wav_indices.first() {
                    Some(&i) if has_audio => Some(ctx.reference(i)?),
                    _ => None,
                };
                Some(LanguageValue::AudioRef(AudioRef {
                    wav,
                    wavs: None,
                    anim,
                    subtitles,
                }))
            } else {
                // No audio: keep the subtitles on their own, or drop the entry entirely.
                subtitles.map(LanguageValue::Subtitles)
            };

            if let Some(value) = lang_value {
                wav.languages.insert(*language, value);
            }
        }

        if wav.switch_group.is_some() && !wav.has_audio() {
            return Err(SweetDialogEventError::SwitchGroupWithoutWavs.into());
        }

        'name_search: for value in wav.languages.values() {
            let (wav_candidate, anim_candidate) = match value {
                LanguageValue::AudioRef(AudioRef {
                    wav, wavs, anim, ..
                }) => {
                    let anim_rid = anim.as_ref().map(|f| match f {
                        FacialAnimation::Standard(rid) | FacialAnimation::Typed { id: rid, .. } => {
                            *rid
                        }
                    });

                    let wav_rid = wav.or_else(|| wavs.as_ref().and_then(|w| w.first().copied()));

                    (wav_rid, anim_rid)
                }
                LanguageValue::Subtitles(_) => continue,
            };
            for candidate in wav_candidate.into_iter().chain(anim_candidate) {
                if let Some(name) = get_name(candidate, raw.wav_hash) {
                    wav.name = name;
                    break 'name_search;
                }
            }
        }

        Ok(wav)
    }
}

/// Recursively converts a flat `containers` map into a `DialogContainer` tree, starting at `container_ref`.
/// Entries are consumed from the map as they are claimed by their parent.
pub(super) fn build_dlge_container(
    containers: &mut IndexMap<raw::TypedIndex, raw::TypedContainer>,
    ctx: &ReadCtx,
    container_ref: raw::TypedIndex,
    depth: usize,
) -> SweetResult<DialogContainer> {
    if depth > MAX_DEPTH {
        return Err(SweetDialogEventError::TooDeep(MAX_DEPTH).into());
    }

    let raw =
        containers
            .swap_remove(&container_ref)
            .ok_or(SweetDialogEventError::BadContainerRef(
                container_ref.into_bits(),
            ))?;

    convert_container(containers, ctx, raw, depth).map_err(|e| in_container(container_ref, e))
}

/// Random and Sequence containers don't use `group_hash`/`default_hash`, this ensures they're always zero.
fn check_for_null_hashes(container: &raw::Container) -> SweetResult<()> {
    match (container.group_hash, container.default_hash) {
        (0, 0) => Ok(()),
        _ => Err(SweetError::Malformed(
            "Random and Sequence containers must not have a switch group or default hash",
        )),
    }
}

fn convert_container(
    containers: &mut IndexMap<raw::TypedIndex, raw::TypedContainer>,
    ctx: &ReadCtx,
    raw: raw::TypedContainer,
    depth: usize,
) -> SweetResult<DialogContainer> {
    match raw {
        raw::TypedContainer::WavFile(wav) => {
            Ok(DialogContainer::WavFile(WavFile::from_raw(ctx, wav)?))
        }

        raw::TypedContainer::Random(container) => {
            check_for_null_hashes(&container)?;

            let mut random = Random {
                cases: None,
                weight: None,
                containers: vec![],
            };
            for meta in container.metadata {
                let raw_weight = meta.hashes.first().copied().unwrap_or(0);
                let weight = Some(if ctx.cx.hex_precision() {
                    WeightValue::Hex(format!("{:06X}", raw_weight))
                } else {
                    WeightValue::Float(raw_weight as f64 / 0xFFFFFF as f64)
                });
                let mut child = build_dlge_container(containers, ctx, meta.type_index, depth + 1)?;
                child.set_weight(weight);
                random.containers.push(child);
            }
            Ok(DialogContainer::Random(random))
        }

        raw::TypedContainer::Switch(container) => {
            let key = ctx.resolve_switch(container.group_hash);
            let default = ctx.resolve_switch(container.default_hash);
            let mut switch = Switch {
                key,
                default,
                cases: None,
                weight: None,
                containers: vec![],
            };

            for meta in container.metadata {
                let cases: Vec<String> =
                    meta.hashes.iter().map(|h| ctx.resolve_switch(*h)).collect();

                let mut child = build_dlge_container(containers, ctx, meta.type_index, depth + 1)?;
                child.set_cases(Some(cases));
                switch.containers.push(child);
            }
            Ok(DialogContainer::Switch(switch))
        }

        raw::TypedContainer::Sequence(container) => {
            check_for_null_hashes(&container)?;

            let mut sequence = Sequence {
                cases: None,
                weight: None,
                containers: vec![],
            };
            for meta in container.metadata {
                sequence.containers.push(build_dlge_container(
                    containers,
                    ctx,
                    meta.type_index,
                    depth + 1,
                )?);
            }
            Ok(DialogContainer::Sequence(sequence))
        }
    }
}

fn in_container(index: raw::TypedIndex, source: SweetError) -> SweetError {
    SweetDialogEventError::Container {
        index: index.into_bits(),
        source: Box::new(source),
    }
    .into()
}
