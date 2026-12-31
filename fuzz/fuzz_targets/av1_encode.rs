//! Encodes any bytes as a short sequence of small pictures with `pieria-av1enc`, at a size,
//! bit depth, quantizer, key frame interval, frame count, in-loop filters and rate control
//! the first bytes choose, and reads each temporal unit back with Pieria's own AV1 header
//! parser, which follows the references: nothing panics, each unit holds one shown frame of
//! the size asked for, a key frame at the start of each interval and an inter frame otherwise,
//! at the quantizer it reports (at constant quality, the one asked for or a coarser one),
//! within Annex A's least compression ratio, its tiles are the ones its tiling asks for, end to
//! end up to the end of the unit, its CDFs are saved and loaded only when the tiling carries
//! them, its loop filter levels are 0 unless the deblocking filter is on, its CDEF strengths 0
//! unless CDEF is, it uses no loop restoration unless that is on, and the reconstruction has
//! the picture's shape, at the speed preset a few bits ask for; and, if a bit asks, that coding
//! the frames again on 3 threads gives the same units. Whether the tiles decode is checked against a real decoder in the crate's
//! tests, not here.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_av1enc::{Gop, Picture, Preset, Rate, Settings, Spacing, Tiling, Tools};
use pieria_core::{Limits, Threads};
use pieria_headers::av1::{FrameType, Stream};

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d, e, t], samples)) = data.split_first_chunk::<6>() else {
        return;
    };
    let settings = Settings {
        width: 1 + u32::from(a % 80),
        height: 1 + u32::from(b % 80),
        bit_depth: if c & 1 == 1 { 10 } else { 8 },
        quantizer: 1 + d % 255,
    };
    // Bits 0-1 of `e`: 1 to 4 frames; bits 2-3: a key frame every 1 to 4; bit 4: the
    // deblocking filter; bit 5: CDEF; bit 6: loop restoration; bit 7: a target bit rate of
    // 1 to 256 kilobits a second at 25 frames a second, from `d`.
    let frames = 1 + usize::from(e & 3);
    let key_interval = 1 + u32::from((e >> 2) & 3);
    let tools = Tools {
        deblock: e & 0x10 != 0,
        cdef: e & 0x20 != 0,
        restoration: e & 0x40 != 0,
    };
    // Bits 0-1 of `t`: about 2^n tile columns; bits 2-3: rows; bits 5-6: 1 to 4 tile groups;
    // bit 4: CDFs carried; bit 7: tiles of one superblock each, their sizes coded.
    let (sb_cols, sb_rows) = (settings.width.div_ceil(64), settings.height.div_ceil(64));
    let mut tiling = if t & 0x80 != 0 {
        Tiling {
            spacing: Spacing::Sizes {
                columns: vec![1; sb_cols as usize],
                rows: vec![1; sb_rows as usize],
            },
            ..Tiling::default()
        }
    } else {
        Tiling::uniform(t & 3, (t >> 2) & 3)
    };
    tiling.carry_cdfs = t & 0x10 != 0;
    tiling.groups = 1 + u32::from((t >> 5) & 3);
    let tile_count = match &tiling.spacing {
        Spacing::Uniform {
            columns_log2,
            rows_log2,
        } => {
            let count = |sbs: u32, log2: u8| {
                let log2 = u32::from(log2).min(sbs.next_power_of_two().trailing_zeros());
                sbs.div_ceil(sbs.div_ceil(1 << log2))
            };
            count(sb_cols, *columns_log2) * count(sb_rows, *rows_log2)
        }
        Spacing::Sizes { .. } => sb_cols * sb_rows,
    };
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let max = (1u16 << settings.bit_depth) - 1;
    // The bytes, repeated as needed, as samples of the bit depth; a flat grey without any.
    let mut source = samples.iter().cycle();
    let mut plane = |n: usize| -> Vec<u16> {
        (0..n)
            .map(|i| match source.next() {
                Some(&s) if settings.bit_depth > 8 => (u16::from(s) << 2 | (i as u16 & 3)) & max,
                Some(&s) => u16::from(s),
                None => 1 << (settings.bit_depth - 1),
            })
            .collect()
    };
    // Bits 2-4 of `c`: the speed preset, 0 to 5 (6 held to 5), or with 7 `LIVE`.
    let mut gop = Gop::tiled(settings, key_interval, &tiling, &Limits::default())
        .unwrap()
        .with_reconstruction()
        .with_tools(tools)
        .with_preset(match (c >> 2) & 7 {
            7 => Preset::LIVE,
            n => Preset::new(n),
        });
    let sized = e & 0x80 != 0;
    if sized {
        let rate = Rate::TargetBitrate {
            bits_per_second: 1000 * (1 + u64::from(d)),
            frame_rate: (25, 1),
        };
        gop = gop.with_rate(rate).unwrap();
    }
    // Bit 1 of `c`: the same frames coded again on 3 threads, which must give the same units.
    let mut threaded = (c & 2 != 0).then(|| gop.clone().with_threads(Threads::new(3)));
    let mut reader = Stream::new();
    for n in 0..frames {
        let (y, u, v) = (plane(w * h), plane(cw * ch), plane(cw * ch));
        let coded = gop
            .encode(&Picture {
                y: &y,
                u: &u,
                v: &v,
            })
            .unwrap();
        if let Some(threaded) = threaded.as_mut() {
            let again = threaded
                .encode(&Picture {
                    y: &y,
                    u: &u,
                    v: &v,
                })
                .unwrap();
            assert_eq!(again, coded);
        }
        let frames = reader
            .temporal_unit(&coded.data, &Limits::default())
            .unwrap();
        assert_eq!(frames.len(), 1);
        let header = &frames[0].header;
        let key = n % key_interval as usize == 0;
        let kind = if key { FrameType::Key } else { FrameType::Inter };
        assert_eq!(header.frame_type, kind);
        assert!(header.show_frame);
        assert_eq!(
            (header.size.frame_width, header.size.frame_height),
            (settings.width, settings.height)
        );
        // A frame past its byte bound is coded again coarser, never finer.
        assert_eq!(header.quantization.base_q_idx, coded.quantizer);
        if !sized {
            assert!(coded.quantizer >= settings.quantizer);
        }
        // Annex A's least compression ratio: the frame OBU within 128 bytes plus 1.25 times
        // the uncompressed size.
        let frame_obu = (coded.data.len() - 2 - gop.encoder().sequence_header().len()) as u64;
        let uncompressed = (u64::from(settings.width) * u64::from(settings.height) * 15) >> 3;
        assert!(frame_obu <= 128 + uncompressed * 5 / 4);
        let levels = header.loop_filter.loop_filter_level;
        if !tools.deblock {
            assert_eq!(levels, [0; 4]);
        }
        if levels[0] == 0 && levels[1] == 0 {
            assert_eq!(levels, [0; 4]);
        }
        let cdef = &header.cdef;
        if !tools.cdef {
            assert_eq!(cdef.cdef_bits, 0);
            assert_eq!(cdef.cdef_y_pri_strength[0], 0);
            assert_eq!(cdef.cdef_uv_sec_strength[0], 0);
        }
        if !tools.restoration {
            assert_eq!(header.loop_restoration.frame_restoration_type, [0; 3]);
        }
        let info = &header.tile_info;
        assert_eq!(info.num_tiles(), tile_count);
        assert!(u32::from(info.context_update_tile_id) < tile_count);
        assert_eq!(header.disable_frame_end_update_cdf, !tiling.carry_cdfs);
        let loads = !key && tiling.carry_cdfs;
        assert_eq!(header.primary_ref_frame, if loads { 0 } else { 7 });
        let tiles = &frames[0].tiles;
        assert_eq!(tiles.len() as u32, tile_count);
        let last = tiles.last().unwrap();
        assert_eq!(last.offset + last.size, coded.data.len());
        assert!(tiles.windows(2).all(|p| p[0].offset + p[0].size <= p[1].offset));
        // The tile ends in its trailing bit: the last byte isn't zero.
        assert_ne!(coded.data.last(), Some(&0));
        let sizes: Vec<usize> = coded.reconstruction.iter().map(Vec::len).collect();
        assert_eq!(sizes, [w * h, cw * ch, cw * ch]);
        assert!(coded.reconstruction.iter().flatten().all(|&s| s <= max));
    }
});
