use bimap::BiMap;
use binrw::{binread, NullString};

use crate::sweet::hashlist::{GameHashes, HashKind, HashListError};

#[binread]
#[br(little)]
pub(super) struct Header {
    pub magic: [u8; 4],
    pub version: u32,
    /// CRC32 of everything after the header.
    pub checksum: u32,
}

#[binread]
#[br(little)]
struct Entry {
    hash: u32,
    #[br(try_map = |s: NullString| String::from_utf8(s.0))]
    name: String,
}

#[binread]
#[br(little)]
struct Section {
    #[br(temp)]
    count: u32,
    #[br(count = count)]
    entries: Vec<Entry>,
}

impl From<Section> for BiMap<u32, String> {
    fn from(section: Section) -> Self {
        section
            .entries
            .into_iter()
            .map(|e| (e.hash, e.name))
            .collect()
    }
}

#[binread]
#[br(little)]
pub(super) struct Body {
    tags: Section,
    switches: Section,
    lines: Section,
}

impl TryFrom<Body> for GameHashes {
    type Error = HashListError;

    fn try_from(body: Body) -> Result<Self, Self::Error> {
        let mut lines = body.lines.entries.iter();
        if let Some(line) = lines.find(|e| HashKind::Line.normalise(&e.name) != e.name) {
            return Err(HashListError::LowercaseLine(line.name.clone()));
        }

        Ok(Self {
            tags: body.tags.into(),
            switches: body.switches.into(),
            lines: body.lines.into(),
        })
    }
}

/// Appends `hashes` as a body. Each of a body's three sections are sorted by hash.
/// Fails on a name contained NUL, which can't be stored.
pub(super) fn write_body(out: &mut Vec<u8>, hashes: &GameHashes) -> Result<(), HashListError> {
    for map in [&hashes.tags, &hashes.switches, &hashes.lines] {
        let mut entries: Vec<_> = map.iter().collect();
        entries.sort_unstable_by_key(|&(&hash, _)| hash);

        out.extend((entries.len() as u32).to_le_bytes());
        for (hash, name) in entries {
            if name.contains('\0') {
                return Err(HashListError::NulInName(name.clone()));
            }
            out.extend(hash.to_le_bytes());
            out.extend(name.as_bytes());
            out.push(0);
        }
    }
    Ok(())
}

/// Construct a hash list file with a header.
/// Order: `magic`, `version`, then the CRC32 of `body`, then `body` itself.
pub(super) fn with_header(magic: &[u8; 4], version: u32, body: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + body.len());
    out.extend(magic);
    out.extend(version.to_le_bytes());
    out.extend(crc32fast::hash(&body).to_le_bytes());
    out.extend(body);
    out
}

#[binread]
#[br(little)]
pub(super) struct Contents {
    pub flags: u32,
    pub body: Body,
}

#[binread]
#[br(little)]
pub(super) struct MultiBody {
    #[br(temp)]
    count: u32,
    #[br(count = count)]
    pub contents: Vec<Contents>,
}
