//! Edits an AC-3 or E-AC-3 stream's fields for the test files, where no encoder at hand writes
//! what a test needs: `craft IN OUT EDIT...` rewrites each frame and recomputes its CRCs. The
//! E-AC-3 edits are in `craft/eac3.rs`; those for AC-3 follow. ffmpeg's
//! encoder sets dither in every block, never switches blocks and sends no dynamic range words.
//! The edits:
//!
//! - `nodither`: clears every `dithflag`, so zero-bit mantissas decode to zero in any decoder;
//! - `short=PATTERN`: sets `blksw` of every full-bandwidth channel in the blocks whose digit in
//!   the six-digit PATTERN is 1, so they go through the 256-point transforms;
//! - `dynrng=CODE,...`: gives block 0 of each frame a `dynrng` (hexadecimal), the codes taken
//!   in turn, frame by frame;
//! - `compr=CODE`: gives each frame a `compr`.
//!
//! The last two need room: the frame's annex D fields (`xbsi1` and `xbsi2`, 14 bits each, which
//! ffmpeg writes when given its downmix options) are dropped to make it, and what is left over
//! becomes zero padding before `auxdatae`.

#![allow(
    clippy::indexing_slicing,
    reason = "a tool make.sh runs on the files it has just made, which may stop at the first surprise"
)]

use pieria_ac3::Decoder;

#[path = "craft/eac3.rs"]
mod eac3;

type Edits<'a> = &'a [String];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, edits @ ..] = args.as_slice() else {
        return Err("usage: craft IN OUT EDIT...".into());
    };
    let data = std::fs::read(input)?;
    let mut decoder = Decoder::default();
    let mut out = Vec::new();
    let (mut at, mut index) = (0, 0);
    while at < data.len() {
        let rest = data.get(at..).unwrap_or_default();
        let (frame, size) = decoder.decode(rest)?;
        let (full, acmod) = (frame.layout.full_bandwidth(), frame.layout.acmod);
        let blocks = decoder.block_bits();
        let bytes = rest.get(..size).ok_or("short frame")?;
        if bytes.get(5).is_some_and(|b| b >> 3 > 10) {
            out.extend(eac3::edit(bytes, edits, full, &blocks)?);
        } else {
            out.extend(edit(bytes, edits, index, full, acmod, &blocks)?);
        }
        at += size;
        index += 1;
    }
    std::fs::write(output, out)?;
    Ok(())
}

/// One frame, edited.
fn edit(
    bytes: &[u8],
    edits: Edits<'_>,
    index: usize,
    full: usize,
    acmod: u8,
    blocks: &[usize; 7],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bits: Vec<bool> = (0..bytes.len() * 8)
        .map(|i| bytes[i / 8] >> (7 - i % 8) & 1 == 1)
        .collect();
    let tail = bits.split_off(bits.len() - 18); // auxdatae, crcrsv, crc2
    if tail[0] {
        return Err("a frame with auxiliary data".into());
    }
    bits.truncate(blocks[6]);
    let bsi = Bsi::find(&bits, acmod);
    // Splices go from the last place to the first, so each leaves the places before it alone.
    let mut splices: Vec<(usize, usize, Vec<bool>)> = Vec::new();
    let mut room = false;
    for edit in edits {
        let (name, value) = edit.split_once('=').unwrap_or((edit, ""));
        match name {
            "nodither" => blocks[..6]
                .iter()
                .for_each(|&b| (0..full).for_each(|c| bits[b + full + c] = false)),
            "short" => {
                for (&b, digit) in blocks.iter().zip(value.chars()) {
                    (0..full).for_each(|c| bits[b + c] = digit == '1');
                }
            }
            "dynrng" => {
                let codes: Vec<&str> = value.split(',').collect();
                let flag = blocks[0] + 2 * full;
                splices.push((flag, 1, field(codes[index % codes.len()])?));
                room = true;
            }
            "compr" => {
                splices.push((bsi.compre, 1, field(value)?));
                room = true;
            }
            _ => return Err(format!("unknown edit {edit}").into()),
        }
    }
    if room {
        for (flag, len) in [(bsi.xbsi1e, 15), (bsi.xbsi2e, 15)] {
            if !bits[flag] {
                return Err("no annex D fields to make room with".into());
            }
            splices.push((flag, len, vec![false]));
        }
    }
    splices.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (at, len, with) in splices {
        bits.splice(at..at + len, with);
    }
    let end = bytes.len() * 8 - 18;
    if bits.len() > end {
        return Err("the edits don't fit".into());
    }
    bits.resize(end, false);
    bits.extend(tail);
    let mut out: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    fix_crcs(&mut out);
    Ok(out)
}

/// A present flag and the eight bits of hexadecimal `code`.
fn field(code: &str) -> Result<Vec<bool>, Box<dyn std::error::Error>> {
    let code = u8::from_str_radix(code.trim_start_matches("0x"), 16)?;
    Ok(std::iter::once(true)
        .chain((0..8).rev().map(|i| code >> i & 1 == 1))
        .collect())
}

/// Where the header's optional fields sit (4.3.2).
struct Bsi {
    compre: usize,
    xbsi1e: usize,
    xbsi2e: usize,
}

impl Bsi {
    fn find(bits: &[bool], acmod: u8) -> Self {
        let centre = acmod & 1 != 0 && acmod != 1;
        let mix = 2 * (usize::from(centre) + usize::from(acmod & 4 != 0) + usize::from(acmod == 2));
        let mut at = 16 + 16 + 2 + 6 + 5 + 3 + 3 + mix + 1;
        let mut compre = 0;
        for set in 0..if acmod == 0 { 2 } else { 1 } {
            at += 5; // dialnorm
            if set == 0 {
                compre = at;
            }
            for len in [8, 8, 7] {
                at += 1 + if bits[at] { len } else { 0 };
            }
        }
        at += 2; // copyrightb, origbs
        let xbsi1e = at;
        at += 1 + if bits[at] { 14 } else { 0 };
        Self {
            compre,
            xbsi1e,
            xbsi2e: at,
        }
    }
}

/// The CRC of 6.10.1, from zero.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Recomputes `crc2`, which ends the frame, and `crc1`, which starts the part it covers: the
/// CRC is linear, so `crc1` is the value whose effect over the first 5/8 cancels the rest's.
fn fix_crcs(bytes: &mut [u8]) {
    let size = bytes.len();
    let split = 2 * (((size / 2) >> 1) + ((size / 2) >> 3));
    let crc2 = crc16(&bytes[split..size - 2]);
    bytes[size - 2..].copy_from_slice(&crc2.to_be_bytes());
    bytes[2..4].fill(0);
    let mut want = crc16(&bytes[2..split]);
    // The effect of each bit of crc1 alone, then elimination over GF(2).
    let mut rows: Vec<(u16, u16)> = (0..16)
        .map(|i| {
            let mut probe = vec![0u8; split - 2];
            probe[..2].copy_from_slice(&(1u16 << i).to_be_bytes());
            (crc16(&probe), 1u16 << i)
        })
        .collect();
    let mut solution = 0u16;
    for b in (0..16).rev() {
        let Some(p) = rows.iter().position(|&(e, _)| e >> b & 1 == 1) else {
            continue;
        };
        let pivot = rows.remove(p);
        for row in &mut rows {
            if row.0 >> b & 1 == 1 {
                *row = (row.0 ^ pivot.0, row.1 ^ pivot.1);
            }
        }
        if want >> b & 1 == 1 {
            want ^= pivot.0;
            solution ^= pivot.1;
        }
    }
    bytes[2..4].copy_from_slice(&solution.to_be_bytes());
}
