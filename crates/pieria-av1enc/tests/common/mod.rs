//! What the integration tests share: the moving pictures `files/make.sh` makes.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "each test crate uses its own part of what is shared; a test stops at the first \
              surprise"
)]

use pieria_av1enc::{Gop, Picture, Rate, Settings, Spacing, Tiling, Tools};
use pieria_core::Limits;

/// The tiling a TILES field of `files/make.sh` names, as the `av1_encode` example reads it:
/// `-`, or `u:C:R` or `s:W,…:H,…`, then `:gN` and `:carry`.
pub fn tiling(arg: &str) -> Tiling {
    if arg == "-" {
        return Tiling::default();
    }
    let mut fields = arg.split(':');
    let numbers = |fields: &mut std::str::Split<'_, char>| -> Vec<u32> {
        let list = fields.next().unwrap();
        list.split(',').map(|n| n.parse().unwrap()).collect()
    };
    let mut tiling = match fields.next() {
        Some("u") => Tiling::uniform(
            fields.next().unwrap().parse().unwrap(),
            fields.next().unwrap().parse().unwrap(),
        ),
        Some("s") => {
            let columns = numbers(&mut fields);
            let rows = numbers(&mut fields);
            Tiling {
                spacing: Spacing::Sizes { columns, rows },
                ..Tiling::default()
            }
        }
        _ => panic!("unknown tiling {arg:?}"),
    };
    for field in fields {
        match field {
            "carry" => tiling.carry_cdfs = true,
            _ => tiling.groups = field.strip_prefix('g').unwrap().parse().unwrap(),
        }
    }
    tiling
}

/// The tools a TOOLS field of `files/make.sh` names, as the `av1_encode` example reads it,
/// and the rate after an `@`: a target of that many bits a second at 25 frames a second.
pub fn tools_and_rate(field: &str) -> (Tools, Rate) {
    let (names, rate) = match field.split_once('@') {
        Some((names, bits)) => (
            names,
            Rate::TargetBitrate {
                bits_per_second: bits.parse().unwrap(),
                frame_rate: (25, 1),
            },
        ),
        None => (field, Rate::ConstantQuality),
    };
    let mut tools = Tools::NONE;
    for name in names.split(',') {
        match name {
            "all" => tools = Tools::ALL,
            "none" => {}
            "deblock" => tools.deblock = true,
            "cdef" => tools.cdef = true,
            "restoration" => tools.restoration = true,
            _ => panic!("unknown tool {name:?}"),
        }
    }
    (tools, rate)
}

/// The stream and the reconstructions, as raw video, of every frame of `raw` coded by `gop`.
pub fn encode_gop(mut gop: Gop, raw: &[u8], settings: Settings) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let bytes = (w * h + 2 * cw * ch) * if wide { 2 } else { 1 };
    let (mut stream, mut decoded) = (Vec::new(), Vec::new());
    gop = gop.with_reconstruction();
    for frame in raw.chunks_exact(bytes) {
        let samples: Vec<u16> = if wide {
            let pairs = frame.as_chunks::<2>().0;
            pairs.iter().map(|&b| u16::from_le_bytes(b)).collect()
        } else {
            frame.iter().map(|&b| u16::from(b)).collect()
        };
        let (y, chroma) = samples.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let coded = gop.encode(&Picture { y, u, v }).unwrap();
        stream.extend_from_slice(&coded.data);
        for &s in coded.reconstruction.iter().flatten() {
            if wide {
                decoded.extend_from_slice(&s.to_le_bytes());
            } else {
                decoded.push(s as u8);
            }
        }
    }
    (stream, decoded)
}

/// A sequence of `settings` coded as the fields TILES and TOOLS say, a key frame every
/// `interval` frames.
pub fn tiled_gop(settings: Settings, interval: u32, tiles: &str, tools: &str) -> Gop {
    let (tools, rate) = tools_and_rate(tools);
    Gop::tiled(settings, interval, &tiling(tiles), &Limits::default())
        .unwrap()
        .with_tools(tools)
        .with_rate(rate)
        .unwrap()
}

/// `T( t, P, A )` of `files/make.sh`: a triangle wave of period `p` from 0 to `a`.
fn tri(t: i64, p: i64, a: i64) -> i64 {
    (2 * t.rem_euclid(p) - p).abs() * a / p
}

/// The moving pictures `files/make.sh` makes for `pan`, `zoom` and `noise`, as raw
/// `yuv420p` or `yuv420p10le` bytes: see `moving` there.
pub fn moving(kind: &str, settings: Settings, frames: i64) -> Vec<u8> {
    let (w, h) = (i64::from(settings.width), i64::from(settings.height));
    let wide = settings.bit_depth > 8;
    let mut out = Vec::new();
    for f in 0..frames {
        let planes = [
            (w, h, 1),
            ((w + 1) / 2, (h + 1) / 2, 2),
            ((w + 1) / 2, (h + 1) / 2, 2),
        ];
        for (p, (pw, ph, s)) in (0i64..).zip(planes) {
            for y in 0..ph {
                for x in 0..pw {
                    let v = if kind == "noise" {
                        let n = (2_654_435_761 * x
                            + 2_246_822_519 * y
                            + 3_266_489_917 * p
                            + 668_265_263 * f)
                            & 0xFFFF_FFFF;
                        (n ^ (n >> 15)) & ((1 << settings.bit_depth) - 1)
                    } else {
                        let (mut gx, mut gy) = (16 * s * x, 16 * s * y);
                        if kind == "pan" {
                            (gx, gy) = (gx + 38 * f, gy - 26 * f);
                        } else {
                            gx = (64 * gx + 8 * w * f).div_euclid(64 + f);
                            gy = (64 * gy + 8 * h * f).div_euclid(64 + f);
                        }
                        let v = 20
                            + tri(gx, 640, 90)
                            + tri(gy + gx.div_euclid(3), 448, 70)
                            + tri(gx - 2 * gy + 448 * p, 1024, 60);
                        if wide { v * 4 + (x + y) % 4 } else { v }
                    };
                    if wide {
                        out.extend_from_slice(&(v as u16).to_le_bytes());
                    } else {
                        out.push(v as u8);
                    }
                }
            }
        }
    }
    out
}
