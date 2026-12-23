use std::sync::LazyLock;

use byteorder::LE;
use extended_tea::XTEA;
use glacier_commons::game::GlacierGame;

use crate::sweet::{SweetError, SweetResult};

static XTEA_WOA: LazyLock<XTEA> =
    LazyLock::new(|| XTEA::new(&[0x53527737u32, 0x7506499Eu32, 0xBD39AEE3u32, 0xA59E7268u32]));

static XTEA_KNT: LazyLock<XTEA> =
    LazyLock::new(|| XTEA::new(&[0x68AC3361u32, 0x562B4AA0u32, 0xB9F2771Fu32, 0x28EB3CE7u32]));

pub fn is_symmetric<'d>(game: GlacierGame, strings: impl IntoIterator<Item = &'d [u8]>) -> bool {
    game == GlacierGame::H1
        && strings
            .into_iter()
            .any(|data| xtea_decrypt(game, data).is_err())
}

pub fn xtea_decrypt(game: GlacierGame, data: &[u8]) -> SweetResult<String> {
    if !data.len().is_multiple_of(8) {
        return Err(SweetError::Malformed(
            "invalid XTEA data: data must be in 8-byte blocks",
        ));
    }

    let mut out_data = vec![0; data.len()];

    match game {
        GlacierGame::FL => XTEA_KNT.decipher_u8slice::<LE>(data, &mut out_data),
        GlacierGame::H1 | GlacierGame::H2 | GlacierGame::H3 => {
            XTEA_WOA.decipher_u8slice::<LE>(data, &mut out_data)
        }
    };

    Ok(String::from_utf8(out_data)?
        .trim_end_matches('\0')
        .to_string())
}

pub fn xtea_encrypt(game: GlacierGame, str: &str) -> SweetResult<Vec<u8>> {
    let mut str = str.as_bytes().to_vec();
    str.resize(str.len().next_multiple_of(8), 0);

    let mut out_data = vec![0; str.len()];

    match game {
        GlacierGame::FL => XTEA_KNT.encipher_u8slice::<LE>(&str, &mut out_data),
        GlacierGame::H1 | GlacierGame::H2 | GlacierGame::H3 => {
            XTEA_WOA.encipher_u8slice::<LE>(&str, &mut out_data)
        }
    };

    Ok(out_data)
}

pub fn symmetric_encrypt(str: &str) -> Vec<u8> {
    str.bytes()
        .map(|char| {
            let value = char ^ 226;
            (value & 0x81)
                | (value & 2) << 1
                | (value & 4) << 2
                | (value & 8) << 3
                | (value & 0x10) >> 3
                | (value & 0x20) >> 2
                | (value & 0x40) >> 1
        })
        .collect()
}

pub fn symmetric_decrypt(data: &[u8]) -> SweetResult<String> {
    let data = data
        .iter()
        .map(|&value| {
            ((value & 1)
                | (value & 2) << 3
                | (value & 4) >> 1
                | (value & 8) << 2
                | (value & 16) >> 2
                | (value & 32) << 1
                | (value & 64) >> 3
                | (value & 128))
                ^ 226
        })
        .collect();

    Ok(String::from_utf8(data)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_round_trip() {
        let text = "Hello, 47! \u{e9}\u{4e2d}";
        let encrypted = symmetric_encrypt(text);
        assert_ne!(encrypted, text.as_bytes());
        assert_eq!(symmetric_decrypt(&encrypted).unwrap(), text);
    }
}
