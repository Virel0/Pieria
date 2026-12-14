//! Encodes any bytes as a short sequence of small pictures with `pieria-av1enc`, at a size,
//! bit depth, quantizer, key frame interval, frame count, in-loop filters and rate control
//! the first bytes choose, and reads each temporal unit back with Pieria's own AV1 header
//! parser, which follows the references: nothing panics, each unit holds one shown frame of
//! the size asked for, a key frame at the start of each interval and an inter frame otherwise,
//! at the quantizer it reports (at constant quality, the one asked for or a coarser one),
//! within Annex A's least compression ratio, its one tile runs to the end of the frame OBU, its
//! loop filter levels are 0 unless the deblocking filter is on, its CDEF strengths 0 unless
//! CDEF is, it uses no loop restoration unless that is on, and the reconstruction has the
//! picture's shape. Whether the tiles decode is checked against a real decoder in the crate's
//! tests, not here.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_av1enc::{Gop, Picture, Rate, Settings, Tools};
use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream};

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d, e], samples)) = data.split_first_chunk::<5>() else {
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
    let mut gop = Gop::new(settings, key_interval, &Limits::default())
        .unwrap()
        .with_tools(tools);
    let sized = e & 0x80 != 0;
    if sized {
        let rate = Rate::TargetBitrate {
            bits_per_second: 1000 * (1 + u64::from(d)),
            frame_rate: (25, 1),
        };
        gop = gop.with_rate(rate).unwrap();
    }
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
        let tiles = &frames[0].tiles;
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].offset + tiles[0].size, coded.data.len());
        // The tile ends in its trailing bit: the last byte isn't zero.
        assert_ne!(coded.data.last(), Some(&0));
        let sizes: Vec<usize> = coded.reconstruction.iter().map(Vec::len).collect();
        assert_eq!(sizes, [w * h, cw * ch, cw * ch]);
        assert!(coded.reconstruction.iter().flatten().all(|&s| s <= max));
    }
});
