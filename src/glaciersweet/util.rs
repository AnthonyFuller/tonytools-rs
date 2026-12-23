use std::collections::BTreeSet;

use tonytools::sweet::{
    ditl::DialogSoundTemplateList,
    dlge::{containers::DialogContainer, SweetDialogEvent},
    hashlist::{parse_hex, HashKind},
    locr::LocalizedTextResource,
};

use crate::CliResult;

/// Every hash `find` has seen, by kind.
#[derive(Default)]
pub struct FoundHashes {
    pub soundtags: BTreeSet<u32>,
    pub switches: BTreeSet<u32>,
    pub lines: BTreeSet<u32>,
}

impl FoundHashes {
    pub fn set_mut(&mut self, kind: HashKind) -> &mut BTreeSet<u32> {
        match kind {
            HashKind::Soundtag => &mut self.soundtags,
            HashKind::Switch => &mut self.switches,
            HashKind::Line => &mut self.lines,
        }
    }

    pub fn set(&self, kind: HashKind) -> &BTreeSet<u32> {
        match kind {
            HashKind::Soundtag => &self.soundtags,
            HashKind::Switch => &self.switches,
            HashKind::Line => &self.lines,
        }
    }

    /// Adds `s` as a hash. Resources converted with an empty hash list write every hash as
    /// 8-digit hex, so anything else means something went wrong.
    pub fn add(&mut self, kind: HashKind, s: &str) -> CliResult {
        let hash = parse_hex(s).ok_or_else(|| format!("{s:?} isn't a {kind} hash"))?;
        self.set_mut(kind).insert(hash);
        Ok(())
    }

    /// Every LINE, in every language.
    pub fn locr(&mut self, locr: &LocalizedTextResource) -> CliResult {
        for strings in locr.languages.values() {
            for line in strings.keys() {
                self.add(HashKind::Line, line)?;
            }
        }
        Ok(())
    }

    pub fn ditl(&mut self, ditl: &DialogSoundTemplateList) -> CliResult {
        for soundtag in ditl.soundtags.keys() {
            self.add(HashKind::Soundtag, soundtag)?;
        }
        Ok(())
    }

    /// Soundtags, and every switch: Switch keys and defaults, switch group defaults, and cases.
    pub fn dlge(&mut self, dlge: &SweetDialogEvent) -> CliResult {
        for container in dlge.containers() {
            for case in container.cases().unwrap_or_default() {
                self.add(HashKind::Switch, case)?;
            }

            match container {
                DialogContainer::WavFile(wav) => {
                    self.add(HashKind::Soundtag, &wav.soundtag)?;
                    if let Some(group) = &wav.switch_group {
                        self.add(HashKind::Switch, &group.default)?;
                    }
                }
                DialogContainer::Switch(switch) => {
                    self.add(HashKind::Switch, &switch.key)?;
                    self.add(HashKind::Switch, &switch.default)?;
                }
                DialogContainer::Random(_) | DialogContainer::Sequence(_) => {}
            }
        }
        Ok(())
    }

    /// Adds everything `other` found.
    pub fn merge(&mut self, mut other: FoundHashes) {
        self.soundtags.append(&mut other.soundtags);
        self.switches.append(&mut other.switches);
        self.lines.append(&mut other.lines);
    }
}
