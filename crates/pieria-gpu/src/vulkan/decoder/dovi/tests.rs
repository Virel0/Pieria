use std::cell::RefCell;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_dolby_vision::{Composer, Conversion, Mastering, Picture, Step, compose, to_hdr10};
use pieria_headers::dolby_vision::rpu::{Coef, Dm, Frame as RpuFrame, Piece, Sequence};
use pieria_headers::nal::annex_b;

use crate::decode::{DecodeError, Frame};
use crate::picture::Process;
use crate::picture::dovi::Reshaping;

fn coef(x: f64) -> Coef {
    let fp = (x * f64::from(1u32 << 23)).round() as i64;
    Coef {
        int: fp.div_euclid(1 << 23),
        frac: fp.rem_euclid(1 << 23) as u64,
    }
}

fn poly(c: &[f64]) -> Piece {
    Piece::Polynomial {
        order_minus1: (c.len() - 2) as u8,
        coefs: c.iter().map(|&x| coef(x)).collect(),
    }
}

/// The RPU of the picture from access unit `tag`: luma in two pieces whose offset follows the
/// tag, so a picture given another's RPU shows; P by second-order regression and T by a
/// polynomial in one piece and regression in the other, each halving the test picture's chroma
/// (made as Y'CbCr, it is far more saturated than a profile 5 base layer, whose chroma its RPU
/// widens again) with small cross terms; and the display management matrices a public profile 5
/// stream carries (`docs/observations/dolby-vision-profile-5.md`). Colours far past BT.2020's
/// edge, where 32-bit floats part from the reference, are `the_pass_matches_the_cpu_reference`'s
/// to cover.
fn step(tag: u64) -> Step {
    let offset = 0.01 * (tag % 7) as f64;
    let mmr = |k: f64, o: &[[f64; 7]]| Piece::Mmr {
        order_minus1: (o.len() - 1) as u8,
        constant: coef(k),
        coefs: o.iter().map(|r| r.map(coef)).collect(),
    };
    let frame = RpuFrame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots: [vec![0, 400, 623], vec![30, 970], vec![0, 512, 511]],
        nlq_header: None,
        pieces: [
            vec![poly(&[offset, 0.9, 0.1]), poly(&[0.05, 1.05])],
            vec![mmr(
                0.25,
                &[
                    [0.01, 0.49, 0.0, 0.02, -0.01, 0.01, 0.01],
                    [0.0, 0.0, 0.0, -0.01, 0.01, 0.0, 0.0],
                ],
            )],
            vec![
                poly(&[0.26, 0.48]),
                mmr(0.25, &[[-0.01, 0.01, 0.49, 0.01, -0.01, 0.0, 0.01]]),
            ],
        ],
        nlq: None,
    };
    let sequence = Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: 23,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: true,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: 4,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: false,
        disable_residual: true,
    };
    let dm = Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: 1,
        ycc_to_rgb: [8192, 799, 1681, 8192, -933, 1091, 8192, 267, -5545],
        ycc_to_rgb_offset: [0, 1 << 27, 1 << 27],
        rgb_to_lms: [17_081, -349, -349, -349, 17_081, -349, -349, -349, 17_081],
        signal_eotf: 65_535,
        signal_eotf_params: [0, 0],
        signal_eotf_param2: 0,
        signal_bit_depth: 12,
        signal_color_space: 2,
        signal_chroma_format: 0,
        signal_full_range_flag: 1,
        source_min_pq: 62,
        source_max_pq: 3079,
        source_diagonal: 42,
        ext_blocks: Vec::new(),
    };
    let composer = Composer::new(&sequence, &frame).unwrap();
    let conversion = Conversion::new(&dm, composer.hdr_bit_depth()).unwrap();
    Step {
        composer,
        conversion,
        mastering: Mastering::of(&dm),
    }
}

/// Gives each picture its access unit's RPU, noting the tags asked for, in output order.
struct Recorder(Rc<RefCell<Vec<Option<u64>>>>);

impl Reshaping for Recorder {
    fn step(&mut self, tag: Option<u64>) -> Result<Step, DecodeError> {
        self.0.borrow_mut().push(tag);
        Ok(step(tag.unwrap_or(0)))
    }
}

/// A P010 picture's planes, as 10-bit codes.
fn planes(data: &[u8], [w, h]: [u32; 2]) -> Picture {
    let samples: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b) >> 6)
        .collect();
    let luma = (w * h) as usize;
    let [cw, ch] = [w, h].map(|s| s.div_ceil(2) as usize);
    let chroma = &samples[luma..luma + 2 * cw * ch];
    Picture {
        size: [w, h],
        planes: [
            samples[..luma].to_vec(),
            chroma.iter().step_by(2).copied().collect(),
            chroma.iter().skip(1).step_by(2).copied().collect(),
        ],
    }
}

/// Pictures put out, each its P010 bytes and size.
type Pictures = Vec<(Vec<u8>, [u32; 2])>;

/// Each picture of `name` the H.265 decoder on device `index` puts out, with the pass and the
/// picture shader (keeping the size and depth) when `reshape`, and the tags asked for.
fn decode(
    gpu: &crate::Gpu,
    index: usize,
    reshape: bool,
) -> Result<(Pictures, Vec<Option<u64>>), DecodeError> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(path.join("tests/files/hevc-main10-176x144.h265")).unwrap();
    let limits = Limits::default();
    let tags = Rc::new(RefCell::new(Vec::new()));
    let mut out = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        out.push((frame.data.to_vec(), frame.size));
        Ok(())
    };
    let mut decoder = gpu.hevc_decoder(Some(index), &limits);
    if reshape {
        decoder.set_process(Some(Process::default()))?;
        decoder.set_reshaping(Some(Box::new(Recorder(tags.clone()))));
    }
    let mut unit = 0u64;
    for nal in annex_b(&data) {
        let vcl = nal.first().is_some_and(|b| (b >> 1) & 0x3F < 32);
        if vcl && nal.get(2).is_some_and(|b| b & 0x80 != 0) {
            unit += 1;
            decoder.set_tag(Some(unit));
        }
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    drop(decoder);
    let tags = tags.borrow().clone();
    Ok((out, tags))
}

/// Run on a machine whose GPU decodes H.265 through Vulkan Video and runs compute shaders. On
/// every such device, each 10-bit picture through Dolby Vision profile 5's pass and the picture
/// shader (size and depth kept) must be what the CPU reference makes of the same picture decoded
/// without it, with the RPU of the access unit it came from, within one code value but for one
/// sample in 10,000 (and never more than 16), as `processes_pictures_on_their_way_out` allows:
/// where a colour's linear component is near 0, ST 2084's inverse is so steep that 32-bit and
/// 64-bit floats can land a few codes apart.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn turns_profile_5_into_hdr10_as_the_cpu_reference_does() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let mut runs = 0;
        for index in 0..gpu.0.devices.len() {
            let Ok((base, _)) = decode(gpu, index, false) else {
                continue;
            };
            let (got, tags) = match decode(gpu, index, true) {
                Ok(got) => got,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            runs += 1;
            assert_eq!(got.len(), base.len());
            assert_eq!(tags.len(), got.len());
            let mut distinct = tags.clone();
            distinct.sort_unstable();
            distinct.dedup();
            assert_eq!(
                distinct.len(),
                tags.len(),
                "each picture its own access unit"
            );
            let limits = Limits::default();
            let (mut samples, mut worst, mut off) = (0, [0u16; 3], 0);
            for (((picture, size), (decoded, _)), tag) in got.iter().zip(&base).zip(&tags) {
                let step = step(tag.unwrap_or(0));
                let ipt = compose(&step.composer, &planes(decoded, *size), &limits).unwrap();
                let want = to_hdr10(&step.conversion, &ipt, &limits).unwrap();
                let have = planes(picture, *size);
                let mut here = [(0u16, 0usize, 0usize); 3];
                for (((w, h), a), b) in worst
                    .iter_mut()
                    .zip(&mut here)
                    .zip(&want.planes)
                    .zip(&have.planes)
                {
                    for (i, (x, y)) in a.iter().zip(b).enumerate() {
                        let d = x.abs_diff(*y);
                        *w = (*w).max(d);
                        if d > h.0 {
                            h.0 = d;
                            h.2 = i;
                        }
                        h.1 += usize::from(d > 1);
                        samples += 1;
                    }
                }
                off += here.iter().map(|h| h.1).sum::<usize>();
                eprintln!("  tag {tag:?}: largest, count over 1 and where: {here:?}");
            }
            eprintln!(
                "device {index}: {} pictures, {samples} samples, largest differences {worst:?}",
                got.len()
            );
            eprintln!("device {index}: {off} of {samples} samples more than one off");
            assert!(worst.iter().all(|&d| d <= 16), "device {index}: {worst:?}");
            assert!(
                off * 10_000 <= samples,
                "device {index}: {off} of {samples}"
            );
        }
        assert!(runs > 0, "no device decodes H.265 and runs the shader");
    });
}
