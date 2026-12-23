use binrw::{binrw, binwrite, BinRead, BinResult, BinWrite};
use glacier_commons::{
    game::GamePlatform,
    metadata::{FromU64Error, LanguageCode, RuntimeID, RuntimeIDFromHashError},
};
use std::io::{Cursor, Seek, SeekFrom};

use crate::sweet::{SweetContext, SweetError, SweetResult};

// YABS (Yet Another BIN1 (de)Serializer)

#[binrw]
#[brw(big, magic = b"BIN1")]
struct Bin1Header {
    #[brw(pad_before = 1)]
    alignment: u8,
    #[brw(pad_after = 1)]
    segment_count: u8,
    #[brw(pad_after = 4)]
    data_size: u32,
}

impl Bin1Header {
    // Pointers in the data are relative to the header's end.
    const SIZE: usize = 0x10;
}

/// A null pointer.
const NULL: u64 = u64::MAX;

#[binrw]
#[brw(little)]
struct TArray {
    begin: u64,
    end: u64,
    alloc_end: u64,
}

impl TArray {
    const EMPTY: Self = Self {
        begin: NULL,
        end: NULL,
        alloc_end: NULL,
    };
}

#[binrw]
#[brw(little)]
struct RtlvData {
    video_languages: TArray,
    video_rids: TArray,
    subtitle_languages: TArray,
    subtitles: TArray,
}

impl RtlvData {
    const SIZE: usize = 0x60;

    // Field offsets
    const VIDEO_LANGUAGES: u64 = 0x00;
    const VIDEO_RIDS: u64 = 0x18;
    const SUBTITLE_LANGUAGES: u64 = 0x30;
    const SUBTITLES: u64 = 0x48;
}

#[binrw]
#[brw(little)]
struct ZString {
    /// Length, flagged with `ZString::FLAG`.
    #[brw(pad_after = 4)]
    len: u32,
    ptr: u64,
}

impl ZString {
    const SIZE: u64 = 16;
    const ALIGN: u64 = 8;

    const FLAG: u32 = 0x40000000;
}

#[binrw]
#[brw(little)]
struct ZRuntimeResourceID {
    high: u32,
    low: u32,
}

impl ZRuntimeResourceID {
    const SIZE: u64 = 8;
    const ALIGN: u64 = 4;
}

impl TryFrom<ZRuntimeResourceID> for RuntimeID {
    type Error = FromU64Error;

    fn try_from(id: ZRuntimeResourceID) -> Result<Self, Self::Error> {
        RuntimeID::from_u64(((id.high as u64) << 32) | id.low as u64)
    }
}

impl From<RuntimeID> for ZRuntimeResourceID {
    fn from(rid: RuntimeID) -> Self {
        // TODO: Support more than just PC resources.
        let id = rid.as_u64_for(GamePlatform::PC);
        Self {
            high: (id >> 32) as u32,
            low: id as u32,
        }
    }
}

#[binwrite]
#[bw(little, magic = 0x12EBA5EDu32)]
struct RelocationSegment {
    #[bw(calc = offsets.len() as u32 * 4 + 4)]
    size: u32,
    #[bw(calc = offsets.len() as u32)]
    count: u32,
    offsets: Vec<u32>,
}

#[derive(Debug, Default)]
pub(super) struct Rtlv {
    pub video_languages: Vec<LanguageCode>,
    pub video_rids: Vec<RuntimeID>,
    pub subtitle_languages: Vec<LanguageCode>,
    pub subtitles: Vec<String>,
}

impl Rtlv {
    /// Reads a whole BIN1 file.
    pub fn read(file: &[u8], cx: &SweetContext) -> SweetResult<Self> {
        let hdr = Bin1Header::read(&mut Cursor::new(file))?;
        let data = file
            .get(Bin1Header::SIZE..Bin1Header::SIZE + hdr.data_size as usize)
            .ok_or(SweetError::Malformed("data size extends past end of file"))?;

        let mut cursor = Cursor::new(data);
        let rtlv = RtlvData::read(&mut cursor)?;

        Ok(Rtlv {
            video_languages: read_languages(&mut cursor, &rtlv.video_languages, cx)?,
            video_rids: read_array::<ZRuntimeResourceID>(
                &mut cursor,
                &rtlv.video_rids,
                ZRuntimeResourceID::SIZE,
            )?
            .into_iter()
            .map(RuntimeID::try_from)
            .collect::<Result<_, _>>()
            .map_err(RuntimeIDFromHashError::from)?,
            subtitle_languages: read_languages(&mut cursor, &rtlv.subtitle_languages, cx)?,
            subtitles: read_strings(&mut cursor, &rtlv.subtitles, cx)?,
        })
    }

    pub fn serialize(&self, cx: &SweetContext) -> SweetResult<Vec<u8>> {
        let mut writer = Bin1Writer::new();

        // The root's arrays are patched in as each one is written.
        writer.append(&vec![0u8; RtlvData::SIZE])?;
        writer.write_languages(RtlvData::VIDEO_LANGUAGES, &self.video_languages, cx)?;
        writer.write_rids(RtlvData::VIDEO_RIDS, &self.video_rids)?;
        writer.write_languages(RtlvData::SUBTITLE_LANGUAGES, &self.subtitle_languages, cx)?;
        writer.write_strings(RtlvData::SUBTITLES, &self.subtitles, cx)?;

        Ok(writer.finish()?)
    }
}

/// Reads the elements of `array`, each `elem_size` bytes.
fn read_array<T>(cursor: &mut Cursor<&[u8]>, array: &TArray, elem_size: u64) -> SweetResult<Vec<T>>
where
    T: for<'a> BinRead<Args<'a> = ()>,
{
    if array.begin == NULL {
        return Ok(Vec::new());
    }

    let size = array
        .end
        .checked_sub(array.begin)
        .ok_or(SweetError::Malformed("array ends before it begins"))?;
    cursor.set_position(array.begin);
    Ok((0..size / elem_size)
        .map(|_| T::read_le(cursor))
        .collect::<BinResult<_>>()?)
}

fn read_strings(
    cursor: &mut Cursor<&[u8]>,
    array: &TArray,
    cx: &SweetContext,
) -> SweetResult<Vec<String>> {
    read_array::<ZString>(cursor, array, ZString::SIZE)?
        .into_iter()
        .map(|string| {
            let start = string.ptr as usize;
            let len = (string.len & !ZString::FLAG) as usize;
            let bytes = cursor
                .get_ref()
                .get(start..start + len)
                .ok_or(SweetError::Malformed("string extends past the data"))?;
            cx.xtea_decrypt(bytes)
        })
        .collect()
}

fn read_languages(
    cursor: &mut Cursor<&[u8]>,
    array: &TArray,
    cx: &SweetContext,
) -> SweetResult<Vec<LanguageCode>> {
    read_strings(cursor, array, cx)?
        .into_iter()
        .map(|name| Ok(LanguageCode::try_from(name.as_str())?))
        .collect()
}

/// Builds a BIN1 data section, recording the position of every pointer it
/// writes for the relocation segment. Writes always append, except `patch`.
struct Bin1Writer {
    data: Cursor<Vec<u8>>,
    relocs: Vec<u32>,
}

impl Bin1Writer {
    fn new() -> Self {
        Self {
            data: Cursor::new(Vec::new()),
            relocs: Vec::new(),
        }
    }

    fn len(&self) -> u64 {
        self.data.get_ref().len() as u64
    }

    fn append<T: for<'a> BinWrite<Args<'a> = ()>>(&mut self, value: &T) -> BinResult<()> {
        value.write_le(&mut self.data)
    }

    /// Overwrites the bytes at `at` with `value`.
    fn patch<T: for<'a> BinWrite<Args<'a> = ()>>(&mut self, at: u64, value: &T) -> BinResult<()> {
        self.data.set_position(at);
        value.write_le(&mut self.data)?;
        self.data.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// Pads with zeros until `len() % align == rem`.
    fn pad_to(&mut self, align: u64, rem: u64) -> BinResult<()> {
        while self.len() % align != rem {
            self.append(&0u8)?;
        }
        Ok(())
    }

    /// Points the TArray at `header` to `count` elements of `elem_size` bytes
    /// aligned to `align`, which the caller appends next.
    /// Returns where they start, or `None` if the array is empty.
    fn begin_array(
        &mut self,
        header: u64,
        count: usize,
        elem_size: u64,
        align: u64,
    ) -> BinResult<Option<u64>> {
        // All three pointers are relocated, even when null.
        self.relocs
            .extend([0, 8, 16].map(|offset| (header + offset) as u32));

        if count == 0 {
            self.patch(header, &TArray::EMPTY)?;
            return Ok(None);
        }

        // The element count sits just before the aligned data.
        self.pad_to(align, align - 4)?;
        self.append(&(count as u32))?;

        let begin = self.len();
        let end = begin + count as u64 * elem_size;
        self.patch(
            header,
            &TArray {
                begin,
                end,
                alloc_end: end,
            },
        )?;
        Ok(Some(begin))
    }

    fn write_strings(
        &mut self,
        header: u64,
        strings: &[String],
        cx: &SweetContext,
    ) -> SweetResult<()> {
        let Some(begin) = self.begin_array(header, strings.len(), ZString::SIZE, ZString::ALIGN)?
        else {
            return Ok(());
        };

        // The ZStrings come first, patched once each string's position is known.
        self.append(&vec![0u8; strings.len() * ZString::SIZE as usize])?;

        for (i, string) in strings.iter().enumerate() {
            let encrypted = cx.xtea_encrypt(string)?;
            let len = encrypted.len() as u32;

            // The bytes are preceded by their length, the ZString points past it.
            self.pad_to(4, 0)?;
            self.append(&len)?;

            let record = begin + i as u64 * ZString::SIZE;
            let ptr = self.len();
            self.patch(
                record,
                &ZString {
                    len: len | ZString::FLAG,
                    ptr,
                },
            )?;
            self.relocs.push((record + 8) as u32);

            // An empty string still gets a (zero) byte.
            match encrypted.is_empty() {
                true => self.append(&0u8)?,
                false => self.append(&encrypted)?,
            }
        }

        Ok(())
    }

    fn write_rids(&mut self, header: u64, rids: &[RuntimeID]) -> BinResult<()> {
        let (size, align) = (ZRuntimeResourceID::SIZE, ZRuntimeResourceID::ALIGN);
        if self.begin_array(header, rids.len(), size, align)?.is_some() {
            for &rid in rids {
                self.append(&ZRuntimeResourceID::from(rid))?;
            }
        }
        Ok(())
    }

    fn write_languages(
        &mut self,
        header: u64,
        languages: &[LanguageCode],
        cx: &SweetContext,
    ) -> SweetResult<()> {
        let names: Vec<String> = languages.iter().map(|&l| String::from(l)).collect();
        self.write_strings(header, &names, cx)
    }

    /// The complete file: header, data and relocation segment.
    fn finish(mut self) -> BinResult<Vec<u8>> {
        // The data is padded to 4 (was only visible when it ends on an empty string).
        self.pad_to(4, 0)?;
        self.relocs.sort();

        let mut file = Cursor::new(Vec::new());
        Bin1Header {
            alignment: 8,
            segment_count: 1,
            data_size: self.len() as u32,
        }
        .write(&mut file)?;
        self.data.get_ref().write_le(&mut file)?;
        RelocationSegment {
            offsets: self.relocs,
        }
        .write(&mut file)?;

        Ok(file.into_inner())
    }
}
