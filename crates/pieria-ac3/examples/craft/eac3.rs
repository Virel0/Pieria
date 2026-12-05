//! The edits `craft` makes to E-AC-3 frames, which have one CRC, `crc2`, over the whole frame
//! after the sync word (E.2.2), and whose size is free, so an edit that needs room grows the
//! frame by whole 16-bit words. Only the header fields ffmpeg's encoder writes are understood:
//! no mixing or informational metadata and no additional information.
//!
//! - `nodither`: sets `dithflage` and clears every `dithflag`, so zero-bit mantissas decode to
//!   zero in any decoder;
//! - `halfrate`: moves the sample rate code into `fscod2`, so a stream of six-block frames at
//!   48, 44.1 or 32 kHz is read at 24, 22.05 or 16 kHz with the same bits.

use super::{Edits, crc16};

/// One frame, edited.
pub fn edit(
    bytes: &[u8],
    edits: Edits<'_>,
    full: usize,
    blocks: &[usize; 7],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bits: Vec<bool> = (0..bytes.len() * 8)
        .map(|i| bytes[i / 8] >> (7 - i % 8) & 1 == 1)
        .collect();
    let tail = bits.split_off(bits.len() - 18); // auxdatae, encinfo, crc2
    if tail[0] {
        return Err("a frame with auxiliary data".into());
    }
    let count = (0..6).take_while(|&b| blocks[b] < blocks[b + 1]).count();
    bits.truncate(blocks[6]);
    let audfrm = audfrm_start(&bits)?;
    let six = count == 6;
    for edit in edits {
        match edit.as_str() {
            "nodither" => {
                // expstre and ahte, snroffststr, transproce, blkswe, then dithflage.
                let dithflage = audfrm + if six { 2 } else { 0 } + 2 + 1 + 1;
                if bits[dithflage] {
                    return Err("a frame that already has dither flags".into());
                }
                let blkswe = bits[dithflage - 1];
                bits[dithflage] = true;
                for &b in blocks[..count].iter().rev() {
                    let at = b + if blkswe { full } else { 0 };
                    bits.splice(at..at, std::iter::repeat_n(false, full));
                }
            }
            "halfrate" => {
                let fscod = 16 + 2 + 3 + 11;
                if bits[fscod] && bits[fscod + 1] || !six {
                    return Err("a frame at a reduced rate or of fewer than six blocks".into());
                }
                let code = [bits[fscod], bits[fscod + 1]];
                bits[fscod..fscod + 4].copy_from_slice(&[true, true, code[0], code[1]]);
            }
            _ => return Err(format!("unknown E-AC-3 edit {edit}").into()),
        }
    }
    let words = (bits.len() + 18).div_ceil(16).max(bytes.len() / 2);
    bits.resize(words * 16 - 18, false);
    bits.extend(tail);
    // frmsiz: the frame's size in words, less one.
    let frmsiz = words - 1;
    for i in 0..11 {
        bits[16 + 2 + 3 + i] = frmsiz >> (10 - i) & 1 == 1;
    }
    let mut out: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
        .collect();
    let size = out.len();
    let crc = crc16(&out[2..size - 2]);
    out[size - 2..].copy_from_slice(&crc.to_be_bytes());
    Ok(out)
}

/// Where the audio frame starts, after a header with none of the optional metadata.
fn audfrm_start(bits: &[bool]) -> Result<usize, Box<dyn std::error::Error>> {
    let field = |at: usize, n: usize| (at..at + n).fold(0, |v, i| v << 1 | usize::from(bits[i]));
    let (strmtyp, fscod, acmod) = (field(16, 2), field(32, 2), field(36, 3));
    let blocks = if fscod == 3 { 3 } else { field(34, 2) };
    if strmtyp != 0 || acmod == 0 {
        return Err("only independent frames other than dual mono".into());
    }
    let mut at = 16 + 2 + 3 + 11 + 2 + 2 + 3 + 1 + 5 + 5;
    at += 1 + if bits[at] { 8 } else { 0 }; // compr
    if bits[at] || bits[at + 1] {
        return Err("a frame with mixing or informational metadata".into());
    }
    at += 2;
    if blocks != 3 {
        at += 1; // convsync
    }
    if bits[at] {
        return Err("a frame with additional information".into());
    }
    Ok(at + 1)
}
