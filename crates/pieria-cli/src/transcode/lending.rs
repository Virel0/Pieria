//! Decoded pictures lent to the encoder where they are, on the GPU, instead of copied: when, and how
//! they reach it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use pieria_gpu::decode::Codec;
use pieria_probe::Chroma;

use super::LENT_AHEAD;
use super::encode::Lent;
use super::encoders::Choice;
use super::options::Options;
use crate::Failure;
use crate::gpu_decode::cpu;
use crate::gpu_decode::decoder::Decoder;
use crate::gpu_decode::nvdec::Api;
use crate::gpu_decode::process::Wanted;

/// The pictures an encoder may hold at once where the decoder lends them: those decoded ahead,
/// one being handed over at each end, the first of the next segment, and the three VA-API's
/// encoder keeps ([`pieria_vaapi::encode::Encoder::encode_segment_from`]).
const MOST_LENT: usize = LENT_AHEAD + 6;

/// NVDEC's pictures left on the GPU for NVENC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Kept {
    /// The size they're said to have.
    pub(super) of: [u32; 2],
    /// The size and bits a sample to give them, or none for their own.
    pub(super) size: Option<[u32; 2]>,
    pub(super) depth: Option<u8>,
}

/// How a run's pictures reach the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lends {
    /// In host memory.
    No,
    /// In VA-API's surfaces.
    Vaapi,
    /// In CUDA memory.
    Nvidia(Kept),
}

impl Lends {
    /// How they do where `lending` says so.
    pub(super) fn by((vaapi, kept): Lending<'_>) -> Self {
        match kept {
            Some(kept) => Self::Nvidia(kept),
            None if vaapi.get() => Self::Vaapi,
            None => Self::No,
        }
    }
}

/// Whether VA-API's decoder may lend its pictures, and how NVDEC's stay on the GPU, if they do.
pub(super) type Lending<'a> = (&'a Cell<bool>, Option<Kept>);

/// The most a side shrinks by in NVDEC, as a fraction: 1080 rows to 480. Its scaler loses detail past
/// that, where the shader's doesn't (`docs/benchmarks/2026-12-28-transcode-nvidia-kept.md`).
const MOST_SHRUNK: [u64; 2] = [9, 4];

/// How NVDEC's pictures stay on the GPU for NVENC, or none where they go through host memory
/// (`docs/decisions/nvdec.md`).
///
/// They stay where `api` and the encoder are those two and `processing` is nothing, or a smaller size
/// or 8 bits of 10, which they're given there. The stream is one of `codec`, its pictures of `size` with
/// `bits` a sample, known to be of the `limited` range or not. The shaders make the rest: a filter named, a larger
/// size or one under [`MOST_SHRUNK`], an odd one, whose last column NVDEC would leave out, and fewer
/// bits of the full range or one unsaid, as the full range's aren't a shift apart.
pub(super) fn on_nvidia(
    o: &Options,
    (api, codec): (Api, Codec),
    processing: &Wanted,
    (size, bits, limited): ([u32; 2], Option<u8>, bool),
) -> Option<Kept> {
    let both = (api, o.encoder.choice) == (Api::Nvdec, Choice::Nvenc);
    // It has no other, and the probe says none.
    let bits = if codec == Codec::Vc1 { Some(8) } else { bits };
    let (scale, depth) = (processing.scale, processing.depth);
    let nvdecs = Wanted {
        scale,
        depth: depth.filter(|&d| bits.is_some_and(|bits| d == bits || d < bits && limited)),
        ..Wanted::default()
    };
    let [most, of] = MOST_SHRUNK;
    let fits = size.iter().zip(scale.unwrap_or(size)).all(|(&from, to)| {
        let near = to <= from && u64::from(from) * of <= u64::from(to) * most;
        near && from % 2 == 0 && to % 2 == 0
    });
    let kept = Kept {
        of: size,
        size: scale,
        depth,
    };
    (both && *processing == nvdecs && fits).then_some(kept)
}

/// How NVDEC's pictures stay on the GPU where `auto` has it decode beside NVENC, the encoder asked for;
/// none where the run goes as `auto` settles it otherwise.
///
/// It does so for the 4:2:0 `video` of codecs it was seen to decode exactly, and MPEG-2, on CUDA's first device,
/// NVENC's too, only where the pictures stay there ([`on_nvidia`]): through host memory Vulkan Video's are as
/// fast. Not with a `--device`, which under `auto` numbers Vulkan's.
pub(super) fn beside_nvenc(
    o: &Options,
    (codec, details): (Codec, &pieria_probe::Video),
    processing: &Wanted,
    of: ([u32; 2], Option<u8>, bool),
) -> Option<Kept> {
    let decodes = match codec {
        Codec::H264 => !cpu::deep::probed(details),
        Codec::Av1 | Codec::H265 | Codec::Vp9 => true,
        Codec::Mpeg2 => nvdec_takes_mpeg2(details),
        // VC-1's Advanced profile goes there anyway.
        Codec::Vc1 | Codec::Mpeg4 | Codec::Vp8 => false,
    };
    let whole = details.chroma.is_none_or(|c| c == Chroma::Yuv420);
    if o.api != Api::Auto || o.encoder.device.is_some() || !decodes || !whole {
        return None;
    }
    on_nvidia(o, (Api::Nvdec, codec), processing, of)
}

/// Whether NVDEC is given MPEG-2 of `details`: the Main profile or Simple, which it takes in, by the
/// probe's number for them, H.262's identifier (Table 8-2). MPEG-1 has none.
pub(super) fn nvdec_takes_mpeg2(details: &pieria_probe::Video) -> bool {
    matches!(details.profile, Some(4 | 5)) && details.chroma.is_none_or(|c| c == Chroma::Yuv420)
}

/// Runs `nvdec` where its pictures are `kept`, and `otherwise` where they aren't, or where it was refused
/// or failed before anything was `written`.
pub(super) fn nvdec_first<T>(
    written: &AtomicBool,
    kept: Option<Kept>,
    nvdec: impl FnOnce(Kept) -> Result<T, Failure>,
    otherwise: impl FnOnce() -> Result<T, Failure>,
) -> Result<T, Failure> {
    match kept.map(nvdec) {
        Some(Err(f)) if matches!(f.code, 4 | 5) && !written.load(Ordering::Relaxed) => otherwise(),
        Some(ran) => ran,
        None => otherwise(),
    }
}

/// Runs `run`, its pictures lent on the GPU where they can be. Where a VA-API driver fails that, or
/// NVDEC's pictures aren't of the size said, before anything was `written`, runs it once more with its
/// pictures copied; where one fails that
/// too, with nothing written still, it's status 4, as where a driver refuses.
pub(super) fn lent_or_copied<T>(
    written: &AtomicBool,
    run: impl Fn(&Cell<bool>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let clean = || !written.load(Ordering::Relaxed);
    let lending = Cell::new(true);
    match run(&lending) {
        Err(f) if f.driver && lending.get() && clean() => copied(written, run),
        ran => ran,
    }
}

/// Runs `run`, its pictures copied to host memory. A driver that fails before anything is written is
/// status 4.
pub(super) fn copied<T>(
    written: &AtomicBool,
    run: impl Fn(&Cell<bool>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let clean = || !written.load(Ordering::Relaxed);
    run(&Cell::new(false)).map_err(|f| match f.driver && clean() {
        true => Failure::new(4, f.message),
        false => f,
    })
}

/// Has `decoder` lend its pictures as `lends` says: where each is, right before its frame comes.
pub(super) fn lend(decoder: &mut Decoder<'_>, lends: Lends) -> Rc<Cell<Option<Lent>>> {
    let lent = Rc::new(Cell::new(None));
    let to = Rc::clone(&lent);
    match lends {
        Lends::No => {}
        Lends::Vaapi => {
            decoder.set_lending(MOST_LENT, move |p| to.set(Some(Lent::Vaapi(p))));
        }
        Lends::Nvidia(kept) => {
            let to = move |p| to.set(Some(Lent::Nvidia(p)));
            decoder.keep_on_nvidia((kept.of, kept.size, kept.depth), to);
        }
    }
    lent
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::OsString;
    use std::sync::atomic::AtomicBool;

    use pieria_gpu::decode::Codec;
    use pieria_gpu::picture::{Filter, Matrix};
    use pieria_nvenc::Error;

    use super::{Kept, beside_nvenc, copied, lent_or_copied, nvdec_first, on_nvidia};
    use crate::Failure;
    use crate::gpu_decode::nvdec::Api;
    use crate::gpu_decode::process::Wanted;
    use crate::transcode::gpu_tests::file;
    use crate::transcode::options::{Options, options};

    const FULL: [u32; 2] = [1920, 818];
    const SMALL: [u32; 2] = [1690, 720];

    fn kept(encoder: &str, api: Api, processing: &Wanted, of: ([u32; 2], u8)) -> Option<Kept> {
        let of = (of.0, Some(of.1), true);
        on_nvidia(&asked(encoder), (api, Codec::Av1), processing, of)
    }

    fn asked(encoder: &str) -> Options {
        let args = "in.mkv out --video 0 --starts 0 --codec h264 --api nvdec --encoder";
        let args = args.split(' ').chain([encoder]);
        options(&args.map(OsString::from).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn nvdec_leaves_pictures_on_the_gpu_for_nvenc_alone() {
        let nothing = Wanted::default();
        let of = (FULL, 8);
        let own = Kept {
            of: FULL,
            size: None,
            depth: None,
        };
        assert_eq!(kept("nvenc", Api::Nvdec, &nothing, of), Some(own));
        assert_eq!(kept("vulkan", Api::Nvdec, &nothing, of), None);
        assert_eq!(kept("nvenc", Api::Vulkan, &nothing, of), None);
        // VC-1's depth is always 8.
        let vc1 = (Api::Nvdec, Codec::Vc1);
        let of = (FULL, None, false);
        assert_eq!(on_nvidia(&asked("nvenc"), vc1, &nothing, of), Some(own));
    }

    #[test]
    fn a_smaller_size_and_fewer_bits_are_nvdecs_to_make_and_all_else_the_shaders() {
        let smaller = Wanted {
            scale: Some(SMALL),
            depth: Some(8),
            ..Wanted::default()
        };
        let nvidia = |processing: &Wanted, of| kept("nvenc", Api::Nvdec, processing, of);
        let made = Kept {
            of: FULL,
            size: Some(SMALL),
            depth: Some(8),
        };
        assert_eq!(nvidia(&smaller, (FULL, 8)), Some(made));
        assert_eq!(nvidia(&smaller, (FULL, 10)), Some(made));
        // More bits, an odd size or a larger one.
        let ten_bits = Wanted {
            depth: Some(10),
            ..smaller
        };
        assert_eq!(nvidia(&ten_bits, (FULL, 8)), None);
        assert_eq!(nvidia(&smaller, ([1921, 818], 8)), None);
        assert_eq!(nvidia(&smaller, ([1280, 544], 8)), None);
        // 1080 rows to 480, and less.
        let to = |scale| Wanted {
            scale: Some(scale),
            ..smaller
        };
        assert!(nvidia(&to([854, 480]), ([1920, 1080], 8)).is_some());
        assert_eq!(nvidia(&to([640, 360]), ([1920, 1080], 8)), None);
        assert_eq!(nvidia(&to([1280, 720]), ([3840, 2160], 10)), None);
        for other in [
            Wanted {
                filter: Some(Filter::Bicubic),
                ..smaller
            },
            Wanted {
                matrix: Some(Matrix::Bt601),
                ..smaller
            },
            Wanted {
                tonemap: Some(203),
                ..smaller
            },
            Wanted {
                burn: true,
                ..smaller
            },
        ] {
            assert_eq!(nvidia(&other, (FULL, 8)), None, "{other:?}");
        }
    }

    #[test]
    fn fewer_bits_of_the_full_range_are_the_shaders_to_make() {
        let of_ten_bits = |depth, limited| {
            let wanted = Wanted {
                depth: Some(depth),
                ..Wanted::default()
            };
            let of = (FULL, Some(10), limited);
            on_nvidia(&asked("nvenc"), (Api::Nvdec, Codec::Vp9), &wanted, of).is_some()
        };
        assert_eq!(
            [true, false].map(|limited| of_ten_bits(8, limited)),
            [true, false]
        );
        assert_eq!(
            [true, false].map(|limited| of_ten_bits(10, limited)),
            [true; 2]
        );
    }

    /// Whether `auto` has NVDEC decode the test file `name` for `encoder` with `extra` options.
    fn beside(name: &str, encoder: &str, extra: &[&str], processing: &Wanted) -> bool {
        let limits = pieria_core::Limits::default();
        let source = crate::open(&file(name)).unwrap();
        let report = pieria_probe::probe(&source, &limits).unwrap();
        let (stream, codec) = crate::transcode::video_stream(&report, 0).unwrap();
        let pieria_probe::Details::Video(details) = &stream.details else {
            panic!("no video in {name}");
        };
        let mut o = asked(encoder);
        o.api = Api::Auto;
        for option in extra {
            match *option {
                "vulkan" => o.api = Api::Vulkan,
                "device" => o.encoder.device = Some(0),
                other => panic!("{other}"),
            }
        }
        let of = ([details.width, details.height], details.bit_depth, true);
        beside_nvenc(&o, (codec, details), processing, of).is_some()
    }

    #[test]
    fn auto_has_nvdec_decode_beside_nvenc_what_can_stay_on_the_gpu() {
        let nothing = Wanted::default();
        let h264 = "h264-pyramid-176x144.mkv";
        for name in [
            h264,
            "hevc-main10-176x144.mkv",
            "av1-access-256x144.webm",
            "vp9-altref-256x144.webm",
        ] {
            assert!(beside(name, "nvenc", &[], &nothing), "{name}");
            for encoder in ["auto", "vulkan", "vaapi", "cpu"] {
                assert!(!beside(name, encoder, &[], &nothing), "{name}, {encoder}");
            }
        }
        // Where another interface or a device is named, and for what goes through host memory anyway.
        assert!(!beside(h264, "nvenc", &["vulkan"], &nothing));
        assert!(!beside(h264, "nvenc", &["device"], &nothing));
        let burned = Wanted {
            burn: true,
            ..nothing
        };
        assert!(!beside(h264, "nvenc", &[], &burned));
        // What NVDEC doesn't decode.
        assert!(!beside(
            "mpeg2-interlaced-176x144.mkv",
            "nvenc",
            &[],
            &nothing
        ));
    }

    #[test]
    fn a_run_nvdec_stops_before_anything_is_written_goes_the_other_way() {
        let own = Kept {
            of: FULL,
            size: None,
            depth: None,
        };
        let ran = |kept, code, written: bool| {
            let written = AtomicBool::new(written);
            let nvdec = |_| match code {
                0 => Ok("nvdec"),
                code => Err(Failure::new(code, "stopped")),
            };
            nvdec_first(&written, kept, nvdec, || Ok("vulkan")).map_err(|f| f.code)
        };
        assert_eq!(ran(Some(own), 0, true), Ok("nvdec"));
        assert_eq!(ran(None, 0, false), Ok("vulkan"));
        for code in [4, 5] {
            assert_eq!(ran(Some(own), code, false), Ok("vulkan"));
            assert_eq!(ran(Some(own), code, true), Err(code));
        }
        // The output's own failure, or an unreadable file, would only come again.
        for code in [1, 3] {
            assert_eq!(ran(Some(own), code, false), Err(code));
        }
    }

    #[test]
    fn pictures_of_another_size_than_said_are_copied_instead() {
        let (said, found) = (FULL, [640, 360]);
        let wrong = || crate::gpu_decode::nvdec::failure(Error::OtherSize { said, found });
        let ran = lent_or_copied(&AtomicBool::new(false), |lending| match lending.get() {
            true => Err(wrong()),
            false => Ok("copied"),
        });
        assert_eq!(ran, Ok("copied"));
    }

    #[test]
    fn a_run_that_copies_lends_nothing_and_goes_once() {
        let runs = Cell::new(0);
        let fails = |written: bool| {
            let written = AtomicBool::new(written);
            let ran = copied(&written, |lending| -> Result<(), Failure> {
                assert!(!lending.get());
                runs.set(runs.get() + 1);
                Err(Failure::new(5, "vaSyncSurface failed").by_driver(true))
            });
            ran.map_err(|f| f.code)
        };
        assert_eq!((fails(false), fails(true)), (Err(4), Err(5)));
        assert_eq!(runs.get(), 2);
    }
}
