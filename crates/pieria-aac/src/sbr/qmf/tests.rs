use super::*;
use crate::Decoder;
use pieria_headers::aac::parse_adts;

/// The core's output: `sbr-qmf-core.aac`'s eight frames, decoded as AAC LC.
fn core() -> Vec<f32> {
    let data = include_bytes!("../../../tests/files/sbr-qmf-core.aac");
    let mut decoder = Decoder::from_adts(&parse_adts(data).unwrap()).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (block, used) = decoder.decode_adts(&data[at..]).unwrap();
        out.extend_from_slice(block.channel(0).unwrap());
        at += used;
    }
    out
}

/// Both banks with all 32 of the core's subbands passed and the 32 above empty: what ffmpeg
/// gives for frames without SBR data after one with, frames 4 and 5 of
/// `sbr-qmf-ffmpeg.f32`, which `sbr_qmf_measure.py` wrote.
#[test]
fn the_low_band_matches_ffmpeg() {
    let x = core();
    assert_eq!(x.len(), 8 * 1024);
    let want: Vec<f32> = include_bytes!("../../../tests/files/sbr-qmf-ffmpeg.f32")
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let mut analysis = Analysis::new();
    let mut synthesis = Synthesis::new();
    let mut low = [[Complex::default(); LOW]; SLOTS];
    let mut all = [[Complex::default(); SUBBANDS]; SLOTS];
    let mut out = vec![0.0f32; 2048];
    let mut largest = 0.0f32;
    let mut peak = 0.0f32;
    for (f, frame) in x.chunks(1024).enumerate().take(6) {
        analysis.frame(frame, &mut low);
        for (to, from) in all.iter_mut().zip(&low) {
            to[..LOW].copy_from_slice(from);
        }
        synthesis.frame(&all, &mut out);
        if f >= 4 {
            for (a, b) in out.iter().zip(&want[(f - 4) * 2048..]) {
                largest = largest.max((a - b).abs());
                peak = peak.max(b.abs());
            }
        }
    }
    assert!(peak > 1e-3, "{peak}");
    assert!(
        largest < 1e-8,
        "largest difference {largest} of a peak {peak}"
    );
}
