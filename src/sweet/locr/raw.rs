use binrw::binrw;
use glacier_commons::game::GlacierGame;

use crate::{sweet::SweetContext, util::read_bytes};

/// A localised string, comprised of its LINE hash and the encrypted text.
#[binrw]
#[brw(little)]
pub(super) struct Entry {
    pub hash: u32,
    #[br(temp)]
    #[bw(calc = data.len() as u32)]
    size: u32,
    /// Encrypted text, followed by a null terminator (skipped on read).
    #[br(parse_with = read_bytes, args(size))]
    #[brw(pad_after = 1)]
    pub data: Vec<u8>,
}

/// All strings for one language.
#[binrw]
#[brw(little)]
pub(super) struct Language {
    #[br(temp)]
    #[bw(calc = strings.len() as u32)]
    count: u32,
    #[br(count = count)]
    pub strings: Vec<Entry>,
}

/// Language offsets that are this value mark a language with no strings.
pub(super) const NO_LANGUAGE: u32 = u32::MAX;

/// Whether the file starts with a `load_all_languages` byte, which every game after
/// H2016 has. It's 1 when the LOCR is a `(load_all_languages)` resource.
/// Thanks to Pavle for working out what this byte means!
pub(super) fn has_load_all_languages_byte(cx: &SweetContext) -> bool {
    cx.game() != GlacierGame::H1
}
