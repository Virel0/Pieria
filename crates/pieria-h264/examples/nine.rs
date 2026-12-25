//! Makes a 9-bit H.264 test stream no encoder at hand writes: `nine OUT IN` copies IN, a 10-bit
//! 4:2:0 Annex B stream of x264's, with `bit_depth_luma_minus8` and `bit_depth_chroma_minus8`
//! (7.3.2.1.1) turned from 2 into 1 in its sequence parameter sets, whose codes are as long.
//! The slice data parses the same but for where QPs go round, and decodes away from the source.
//! IN's QPs, as H.264 counts them, must be -6 or more, the lowest 9 bits allow.

type Failure = Box<dyn std::error::Error>;

use pieria_headers::nal::annex_b;

/// The first bits after `level_idc` of a 10-bit 4:2:0 stream: `seq_parameter_set_id` 0 (`1`),
/// `chroma_format_idc` 1 (`010`), then 2 twice (`011`), as a 16-bit number.
const TEN: u16 = 0b1_010_011_011_000000;
/// The same with 1 twice (`010`).
const NINE: u16 = 0b1_010_010_010_000000;
/// The bits those are.
const MASK: u16 = 0b1_111_111_111_000000;

fn main() -> Result<(), Failure> {
    let mut args = std::env::args().skip(1);
    let (Some(out), Some(input), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: nine OUT IN".into());
    };
    let mut stream = Vec::new();
    for nal in annex_b(&std::fs::read(input)?) {
        let mut nal = nal.to_vec();
        if nal.first().is_some_and(|h| h & 0x1F == 7) {
            // After the header byte, profile_idc, the constraint flags and level_idc.
            let codes = nal
                .get_mut(4..)
                .and_then(<[u8]>::first_chunk_mut::<2>)
                .ok_or("a short sequence parameter set")?;
            let v = u16::from_be_bytes(*codes);
            if v & MASK != TEN {
                return Err("not a 10-bit 4:2:0 stream".into());
            }
            *codes = (v & !MASK | NINE).to_be_bytes();
        }
        stream.extend([0, 0, 0, 1]);
        stream.extend(nal);
    }
    std::fs::write(out, stream)?;
    Ok(())
}
