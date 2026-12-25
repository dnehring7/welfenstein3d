// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Byte-level parsing of the original Wolfenstein 3D v1.4 registered
//! (`.WL6`) data files. Everything here operates on plain `&[u8]` buffers
//! so the same code serves the native binary (reads `web/resources/`) and the
//! WebAssembly build (fetches the same files over HTTP).

/// Error returned by every parser in this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub &'static str);

impl core::fmt::Display for ParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ParseError {}

/// Result of decoding a WL6 resource.
pub type Result<T> = core::result::Result<T, ParseError>;

/// Little-endian `u16` at `off`, or `None` if out of bounds.
#[must_use]
pub fn u16_at(buf: &[u8], off: usize) -> Option<u16> {
    buf.get(off..off + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

/// Little-endian `i32` at `off`, or `None` if out of bounds.
#[must_use]
pub fn i32_at(buf: &[u8], off: usize) -> Option<i32> {
    buf.get(off..off + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Little-endian `u32` at `off`, or `None` if out of bounds.
#[must_use]
pub fn u32_at(buf: &[u8], off: usize) -> Option<u32> {
    buf.get(off..off + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Word-based LZ77 decompression (`CAL_CarmackExpand` in `ID_CA.C`).
/// The caller passes `expanded` (the size word that precedes the data in
/// the file). A word whose high byte is `0xa7` (NEARTAG) or `0xa8`
/// (FARTAG) is a copy command: the low byte is the word count. Count 0
/// instead means a literal word whose high byte is `ORed` with the
/// following byte.
///
/// # Errors
///
/// Returns an error if the requested output is too large, a command is
/// truncated, or a copy references bytes outside the expanded data.
pub fn carmack_expand(src: &[u8], expanded: usize) -> Result<Vec<u8>> {
    if expanded > 1_000_000 {
        return Err(ParseError("carmack: bad expanded size"));
    }
    let mut out: Vec<u8> = Vec::with_capacity(expanded);
    let mut si = 0usize;
    while out.len() < expanded {
        let word = u16_at(src, si).ok_or(ParseError("carmack: truncated input"))?;
        si += 2;
        let high = word >> 8;
        let count = (word & 0xff) as usize;
        if high == 0xa7 || high == 0xa8 {
            if count == 0 {
                let next = *src.get(si).ok_or(ParseError("carmack: truncated literal"))?;
                si += 1;
                out.extend_from_slice(&(word | u16::from(next)).to_le_bytes());
            } else if high == 0xa7 {
                // NEARTAG: copy `count` words from `out - offset` words.
                let offset = *src.get(si).ok_or(ParseError("carmack: truncated offset"))? as usize;
                si += 1;
                let mut start = out.len().saturating_sub(offset * 2);
                for _ in 0..count {
                    let pair = [
                        *out.get(start).ok_or(ParseError("carmack: bad offset"))?,
                        *out.get(start + 1).ok_or(ParseError("carmack: bad offset"))?,
                    ];
                    out.extend_from_slice(&pair);
                    start += 2;
                }
            } else {
                // FARTAG: copy `count` words from `dest + offset` words.
                let offset =
                    u16_at(src, si).ok_or(ParseError("carmack: truncated offset"))? as usize;
                si += 2;
                let mut start = offset * 2;
                for _ in 0..count {
                    let pair = [
                        *out.get(start).ok_or(ParseError("carmack: bad offset"))?,
                        *out.get(start + 1).ok_or(ParseError("carmack: bad offset"))?,
                    ];
                    out.extend_from_slice(&pair);
                    start += 2;
                }
            }
        } else {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    Ok(out)
}

/// Word-based RLE expansion (`CA_RLEWexpand` in `ID_CA.C`). Callers skip
/// the leading expanded-size word themselves (as the original does with
/// `source+1`). The output is capped at `words` words. The tag `0xabcd`
/// introduces a repeat count followed by the value to repeat.
///
/// # Errors
///
/// Returns an error if a run is missing its count or value.
pub fn rlew_expand(src: &[u8], words: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(words * 2);
    let mut si = 0usize;
    while si + 2 <= src.len() {
        let word = u16_at(src, si).ok_or(ParseError("rlew: truncated"))?;
        si += 2;
        if word == 0xabcd {
            let count = u16_at(src, si).ok_or(ParseError("rlew: truncated count"))? as usize;
            si += 2;
            let value = u16_at(src, si).ok_or(ParseError("rlew: truncated value"))?;
            si += 2;
            for _ in 0..count {
                out.extend_from_slice(&value.to_le_bytes());
            }
        } else {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    out.truncate(words * 2);
    Ok(out)
}

/// Huffman expansion (`CAL_HuffExpand` in `ID_CA.C`). `dict` is the raw
/// 1024-byte VGADICT/AUDIOT dictionary (256 nodes of two `u16` children).
/// Bits are consumed least-significant-first; the head node is 254.
///
/// # Errors
///
/// Returns an error if the dictionary is too short, a node index is
/// invalid, or the input cannot supply enough bits to decode the output.
pub fn huff_expand(src: &[u8], length: usize, dict: &[u8]) -> Result<Vec<u8>> {
    if dict.len() < 512 * 2 {
        return Err(ParseError("huffman: dict too small"));
    }
    let mut out = Vec::with_capacity(length);
    let mut node = 254usize;
    let mut mask: u16 = 1;
    let mut byte = *src.first().ok_or(ParseError("huffman: empty source"))?;
    let mut si = 1usize;
    while out.len() < length {
        let bit = byte & mask as u8;
        mask <<= 1;
        if mask == 0x100 {
            mask = 1;
            byte = *src.get(si).ok_or(ParseError("huffman: truncated"))?;
            si += 1;
        }
        let child = u16_at(dict, 2 * (2 * node + usize::from(bit != 0)))
            .ok_or(ParseError("huffman: bad node"))?;
        if child < 256 {
            out.push(child as u8);
            node = 254;
        } else {
            node = (child - 256) as usize;
        }
    }
    Ok(out)
}
