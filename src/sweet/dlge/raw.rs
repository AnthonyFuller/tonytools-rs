use std::{
    borrow::Borrow,
    io::{Read, Seek, SeekFrom, Write},
};

use binrw::{binrw, BinRead, BinResult, BinWrite, Endian};
use bitfield_struct::bitfield;
use glacier_commons::game::GlacierGame;
use indexmap::IndexMap;

use crate::{
    sweet::{dlge::SweetDialogEventError, SweetContext, SweetResult},
    util::read_bytes,
};

/// WavFile delays are stored in microseconds.
pub(super) const DELAY_UNITS_PER_SECOND: f64 = 1_000_000.0;

#[bitfield(u16)]
#[derive(PartialEq, Eq, Hash)]
pub(super) struct TypedIndex {
    #[bits(12)]
    index: u16,
    #[bits(4)]
    r#type: u8,
}

impl TypedIndex {
    pub(super) fn with(ty: u8, idx: u16) -> Option<Self> {
        Self::new().with_type(ty).with_index_checked(idx).ok()
    }
}

#[binrw]
#[derive(Debug)]
#[brw(little)]
pub(super) struct Metadata {
    #[br(map = TypedIndex::from_bits)]
    #[bw(map = |t| t.into_bits())]
    pub type_index: TypedIndex,
    #[br(temp)]
    #[bw(calc(hashes.len() as u32))]
    hash_count: u32,
    #[br(count = hash_count)]
    pub hashes: Vec<u32>,
}

/// Raw binary layout for Random, Switch, and Sequence containers.
#[binrw]
#[derive(Debug)]
#[brw(little)]
pub(super) struct Container {
    pub group_hash: u32,
    pub default_hash: u32,
    #[br(temp)]
    #[bw(calc(metadata.len() as u32))]
    metadata_count: u32,
    #[br(count = metadata_count)]
    pub metadata: Vec<Metadata>,
}

#[binrw]
#[derive(Debug)]
#[brw(little)]
pub struct SwitchGroupData {
    pub switch_index: u32,
    pub wav_count: u32,
    pub default_hash: u32,
}

fn read_switch_group<R: Read + Seek>(
    reader: &mut R,
    endian: binrw::Endian,
    (): (),
) -> BinResult<Option<SwitchGroupData>> {
    let flag = u8::read_options(reader, endian, ())?;
    if flag != 0 {
        Ok(Some(SwitchGroupData::read_options(reader, endian, ())?))
    } else {
        Ok(None)
    }
}

fn write_switch_group<W: Write + Seek>(
    value: &Option<SwitchGroupData>,
    writer: &mut W,
    endian: binrw::Endian,
    (): (),
) -> BinResult<()> {
    (value.is_some() as u8).write_options(writer, endian, ())?;
    if let Some(data) = value {
        data.write_options(writer, endian, ())?;
    }
    Ok(())
}

#[binrw]
#[derive(Debug)]
#[brw(little, import(game: GlacierGame))]
pub(super) struct FacialAnimation {
    #[brw(if(game == GlacierGame::FL))]
    pub animation_type: Option<u8>,
    pub index: u32,
}

fn read_wav_indices<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    (wav_count,): (u32,),
) -> BinResult<Vec<u32>> {
    let mut indices = Vec::new();
    for _ in 0..wav_count {
        let idx = u32::read_options(reader, endian, ())?;
        indices.push(idx);
        if idx == u32::MAX {
            break;
        }
    }
    Ok(indices)
}

fn write_wav_indices<W: Write + Seek>(
    indices: &Vec<u32>,
    writer: &mut W,
    endian: Endian,
    _args: (),
) -> BinResult<()> {
    for &idx in indices {
        idx.write_options(writer, endian, ())?;
    }
    Ok(())
}

fn read_subtitles<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    (cx,): (&SweetContext,),
) -> BinResult<Option<String>> {
    let size = u32::read_options(reader, endian, ())?;
    if size == 0 {
        return Ok(None);
    }

    let bytes = read_bytes(reader, endian, (size,))?;

    cx.xtea_decrypt(&bytes)
        .map(Some)
        .map_err(|e| binrw::Error::Custom {
            pos: reader.stream_position().unwrap_or(0),
            err: Box::new(e),
        })
}

fn write_subtitles<W: Write + Seek>(
    subtitles: &Option<String>,
    writer: &mut W,
    endian: Endian,
    (cx,): (&SweetContext,),
) -> BinResult<()> {
    match subtitles {
        None => 0u32.write_options(writer, endian, ())?,
        Some(text) => {
            let pos = writer.stream_position().unwrap_or(0);
            let encrypted = cx.xtea_encrypt(text).map_err(|e| binrw::Error::Custom {
                pos,
                err: Box::new(e),
            })?;
            (encrypted.len() as u32).write_options(writer, endian, ())?;
            writer.write_all(&encrypted)?;
        }
    }
    Ok(())
}

#[binrw]
#[derive(Debug)]
#[brw(little, import(cx: &SweetContext<'__binrw_generated_args_lifetime>, wav_count: u32))]
pub(super) struct LanguageEntry {
    /// \[H2016\] The WavFile's delay, repeated before every language.
    /// Later games store it once, in [`WavFile::delay`].
    #[brw(if(cx.game() == GlacierGame::H1))]
    pub delay: Option<u32>,
    #[br(parse_with = read_wav_indices, args(wav_count))]
    #[bw(write_with = write_wav_indices)]
    pub wav_indices: Vec<u32>,
    #[brw(args(cx.game()))]
    pub anim: FacialAnimation,
    #[br(parse_with = read_subtitles, args(cx))]
    #[bw(write_with = write_subtitles, args(cx))]
    pub subtitles: Option<String>,
}

#[binrw]
#[derive(Debug)]
#[brw(little, import(cx: &SweetContext<'__binrw_generated_args_lifetime>))]
pub(super) struct WavFile {
    #[br(if(cx.game() == GlacierGame::FL), parse_with = read_switch_group)]
    #[bw(if(cx.game() == GlacierGame::FL), write_with = write_switch_group)]
    pub switch_group: Option<SwitchGroupData>,
    pub tag_hash: u32,
    pub wav_hash: u32,
    /// Microseconds between the event triggering and the line playing.
    /// H2016 has this per language instead, in [`LanguageEntry::delay`].
    #[brw(if(cx.game() != GlacierGame::H1))]
    pub delay: Option<u32>,
    #[br(calc(switch_group.as_ref().map_or(1, |d| d.wav_count)))]
    #[bw(ignore)]
    pub(super) wav_count: u32,
    #[br(args { inner: (cx, wav_count) }, count = cx.languages().len())]
    #[bw(args(cx, switch_group.as_ref().map_or(1, |d| d.wav_count)))]
    pub languages: Vec<LanguageEntry>,
}

fn read_containers<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    (cx,): (&SweetContext,),
) -> BinResult<Vec<TypedContainer>> {
    let mut entries = Vec::new();
    let mut pos = reader.stream_position()?;
    let end = reader.seek(SeekFrom::End(0))?;
    loop {
        reader.seek(SeekFrom::Start(pos))?;
        if end - pos <= 2 {
            break;
        }
        entries.push(TypedContainer::read_options(reader, endian, (cx,))?);
        pos = reader.stream_position()?;
    }
    Ok(entries)
}

#[binrw]
#[brw(little, import(cx: &SweetContext<'__binrw_generated_args_lifetime>))]
#[derive(Debug)]
pub(super) enum TypedContainer {
    #[brw(magic = 1u8)]
    WavFile(#[brw(args(cx))] WavFile),
    #[brw(magic = 2u8)]
    Random(Container),
    #[brw(magic = 3u8)]
    Switch(Container),
    #[brw(magic = 4u8)]
    Sequence(Container),
}

impl TypedContainer {
    pub fn type_tag(&self) -> u8 {
        match self {
            Self::WavFile(_) => 0x01,
            Self::Random(_) => 0x02,
            Self::Switch(_) => 0x03,
            Self::Sequence(_) => 0x04,
        }
    }
}

#[binrw]
#[brw(little, import(cx: &SweetContext<'__binrw_generated_args_lifetime>))]
pub(super) struct Dlge {
    pub ditl_index: u32,
    pub clng_index: u32,
    #[br(parse_with = read_containers, args(cx))]
    #[bw(args(cx))]
    pub containers: Vec<TypedContainer>,
    #[br(map = TypedIndex::from_bits)]
    #[bw(map = |t| t.into_bits())]
    pub root: TypedIndex,
}

/// Allows for easy handling of indices in a DLGE file.
/// WavFiles get their own counter. Random, Switch, and Sequence share one.
#[derive(Default)]
pub(super) struct IndexCounter {
    wav: u16,
    other: u16,
}

impl IndexCounter {
    pub fn next(&mut self, container: &TypedContainer) -> SweetResult<TypedIndex> {
        let ty = container.type_tag();
        let counter = if ty == 0x01 {
            &mut self.wav
        } else {
            &mut self.other
        };
        let index =
            TypedIndex::with(ty, *counter).ok_or(SweetDialogEventError::TooManyContainers)?;
        *counter += 1;
        Ok(index)
    }
}

/// Assigns each container its typed index, in file order.
/// WavFiles get their own counter. Random, Switch, and Sequence share one.
pub(super) fn index_containers<C: Borrow<TypedContainer>>(
    containers: impl IntoIterator<Item = C>,
) -> SweetResult<IndexMap<TypedIndex, C>> {
    let mut indices = IndexCounter::default();
    containers
        .into_iter()
        .map(|c| Ok((indices.next(c.borrow())?, c)))
        .collect()
}
