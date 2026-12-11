use pieria_dolby_vision::{Composer, Conversion, Mastering, Step};
use pieria_headers::dolby_vision::rpu::{Coef, Dm, Frame, Piece, Sequence};

use super::{CHROMA, COEFS, LUMA, ORDERS, PARAMS_BYTES, REGRESSION, TABLES, TERMS, params};

/// A simple generator, so every run sees the same RPUs.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn coef(&mut self, low: i64, span: u64, denom: u8) -> Coef {
        Coef {
            int: low + self.below(span) as i64,
            frac: self.next() & ((1u64 << denom) - 1),
        }
    }
}

pub(crate) fn sequence(denom: u8, hdr: u8) -> Sequence {
    Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: denom,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: true,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: hdr - 8,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: false,
        disable_residual: true,
    }
}

pub(crate) fn dm() -> Dm {
    Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: 1,
        ycc_to_rgb: [8192, 819, 1638, 8192, -819, 819, 8192, 205, -4915],
        ycc_to_rgb_offset: [0, 1 << 27, 1 << 27],
        rgb_to_lms: [15_728, 328, 328, 328, 15_728, 328, 328, 328, 15_728],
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
    }
}

/// A random RPU's frame: up to 17 pivots per component, polynomials and regressions of every
/// order, and any coefficients within CCM's ranges.
pub(crate) fn frame(rng: &mut Rng, denom: u8) -> Frame {
    let mut pivots: [Vec<u16>; 3] = Default::default();
    let mut pieces: [Vec<Piece>; 3] = Default::default();
    for cmp in 0..3 {
        let count = 2 + rng.below(16) as usize;
        let mut left = 1023u64;
        for _ in 0..count {
            let p = rng.below(left.min(300) + 1);
            left -= p;
            pivots[cmp].push(p as u16);
        }
        for _ in 1..count {
            let piece = if cmp > 0 && rng.below(3) > 0 {
                let order_minus1 = rng.below(3) as u8;
                let mmr = |rng: &mut Rng| rng.coef(-65_536, 131_072, denom);
                Piece::Mmr {
                    order_minus1,
                    constant: mmr(rng),
                    coefs: (0..=order_minus1)
                        .map(|_| std::array::from_fn(|_| mmr(rng)))
                        .collect(),
                }
            } else {
                let order_minus1 = rng.below(2) as u8;
                Piece::Polynomial {
                    order_minus1,
                    coefs: (0..order_minus1 + 2)
                        .map(|_| rng.coef(-64, 128, denom))
                        .collect(),
                }
            };
            pieces[cmp].push(piece);
        }
    }
    Frame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots,
        nlq_header: None,
        pieces,
        nlq: None,
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn add64(a: (u32, u32), b: (u32, u32)) -> (u32, u32) {
    let (lo, carry) = a.0.overflowing_add(b.0);
    (lo, a.1.wrapping_add(b.1).wrapping_add(u32::from(carry)))
}

fn mul20(a: u32, b: u32) -> u32 {
    let p = u64::from(a) * u64::from(b);
    ((p as u32) >> 20) | (((p >> 32) as u32) << 12)
}

/// `dovi5.comp`'s `regression` and `reconstruct`, step by step in 32-bit words, reading the
/// packed bytes: chroma component `k` (0 or 1), regression piece `piece`, samples `s`.
fn shader_regression(bytes: &[u8], k: usize, piece: usize, s: [u32; 3]) -> u32 {
    let c: Vec<u32> = (0..3)
        .map(|i| {
            let first = word(bytes, 112 + 16 * i) as i32;
            let last = word(bytes, 116 + 16 * i) as i32;
            (s[i] as i32).clamp(first, last) as u32
        })
        .collect();
    let mut t = [0u32; 22];
    t[0] = 1 << 20;
    t[1] = c[0] << 10;
    t[2] = c[1] << 10;
    t[3] = c[2] << 10;
    t[4] = c[0] * c[1];
    t[5] = c[0] * c[2];
    t[6] = c[1] * c[2];
    t[7] = mul20(t[4], t[3]);
    t[8] = c[0] * c[0];
    t[9] = c[1] * c[1];
    t[10] = c[2] * c[2];
    t[11] = mul20(t[4], t[4]);
    t[12] = mul20(t[5], t[5]);
    t[13] = mul20(t[6], t[6]);
    t[14] = mul20(t[7], t[7]);
    for i in 0..7 {
        t[15 + i] = mul20(t[1 + i], t[8 + i]);
    }
    let base = (k * 16 + piece) * TERMS;
    let terms = 1 + 7 * word(bytes, ORDERS + 4 * (k * 16 + piece)) as usize;
    let (mut high, mut low) = ((0u32, 0u32), (0u32, 0u32));
    for (i, &term) in t.iter().enumerate().take(terms) {
        let hi = word(bytes, COEFS + 8 * (base + i)) as i32;
        let lo = word(bytes, COEFS + 8 * (base + i) + 4);
        let p = i64::from(hi) * i64::from(term as i32);
        high = add64(high, (p as u32, (p >> 32) as u32));
        let q = u64::from(lo) * u64::from(term);
        low = add64(low, (q as u32, (q >> 32) as u32));
    }
    let whole = add64(high, ((low.0 >> 20) | (low.1 << 12), low.1 >> 20));
    let rest = low.0 & 0xF_FFFF;
    let denom = word(bytes, 160);
    let v = if (whole.1 as i32) < 0 {
        0
    } else {
        let k_shift = 4 + denom;
        if k_shift >= 20 {
            let s = k_shift - 20;
            if whole.1 != 0 || (whole.0 >> s) > 0xFFFF {
                0xFFFF
            } else {
                whole.0 >> s
            }
        } else {
            let up = 20 - k_shift;
            if whole.1 != 0 || (whole.0 >> (16 - up)) != 0 {
                0xFFFF
            } else {
                (whole.0 << up) + (rest >> k_shift)
            }
        }
    };
    let b = word(bytes, 164);
    ((v.min(0xFFFF) + (1 << (15 - b))) >> (16 - b)).min((1 << b) - 1)
}

/// The shader's P and T for samples `s` from the packed tables, as `dovi5.comp`'s first stage.
fn shader_chroma(bytes: &[u8], s: [u32; 3]) -> [u32; 2] {
    [0, 1].map(|k| {
        let entry = word(bytes, CHROMA + 4 * (k * 1024 + s[k + 1] as usize));
        if entry & REGRESSION != 0 {
            shader_regression(bytes, k, (entry & 0xFF) as usize, s)
        } else {
            entry
        }
    })
}

pub(crate) fn step(composer: Composer) -> Step {
    let conversion = Conversion::new(&dm(), composer.hdr_bit_depth()).unwrap();
    Step {
        composer,
        conversion,
        mastering: Mastering::of(&dm()),
    }
}

/// The shader's arithmetic, on the bytes `params` lays out, gives the composer's I, P and T bit
/// for bit, over random RPUs with every denominator, coefficients at their ends included, and
/// samples across the range and at the edges.
#[test]
fn the_shaders_arithmetic_matches_the_composer() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut regressions = 0;
    for round in 0..400 {
        let denom = (round % 33) as u8;
        let f = frame(&mut rng, denom);
        let Ok(composer) = Composer::new(&sequence(denom, 12), &f) else {
            continue;
        };
        let bytes = params(&step(composer.clone())).unwrap();
        assert_eq!(bytes.len(), PARAMS_BYTES);
        for s in 0..1024u16 {
            assert_eq!(
                word(&bytes, LUMA + 4 * usize::from(s)),
                u32::from(composer.luma(s))
            );
        }
        for n in 0..200 {
            let s = if n < 8 {
                [[0, 0, 0], [1023, 1023, 1023], [0, 1023, 0], [1023, 0, 1023]][n % 4]
            } else {
                [0, 1, 2].map(|_| rng.below(1024) as u32)
            };
            let want = composer.chroma(s.map(|v| v as u16)).map(u32::from);
            let got = shader_chroma(&bytes, s);
            assert_eq!(got, want, "round {round}, samples {s:?}");
            regressions += usize::from([0, 1].iter().any(|&k| {
                word(&bytes, CHROMA + 4 * (k * 1024 + s[k + 1] as usize)) & REGRESSION != 0
            }));
        }
    }
    assert!(
        regressions > 20_000,
        "only {regressions} samples took a regression"
    );
}

/// The extreme coefficients CCM allows still split into words the shader can take.
#[test]
fn extreme_coefficients_pack() {
    for denom in [0u8, 23, 32] {
        for int in [-65_536i64, 65_535] {
            let c = Coef {
                int,
                frac: if denom == 32 {
                    u64::from(u32::MAX)
                } else {
                    (1u64 << denom) - 1
                },
            };
            let mmr = Piece::Mmr {
                order_minus1: 2,
                constant: c,
                coefs: vec![[c; 7]; 3],
            };
            let poly = Piece::Polynomial {
                order_minus1: 0,
                coefs: vec![Coef::default(), Coef { int: 1, frac: 0 }],
            };
            let f = Frame {
                vdr_rpu_id: 0,
                mapping_color_space: 0,
                mapping_chroma_format_idc: 0,
                pivots: [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
                nlq_header: None,
                pieces: [vec![poly], vec![mmr.clone()], vec![mmr]],
                nlq: None,
            };
            let composer = Composer::new(&sequence(denom, 12), &f).unwrap();
            let bytes = params(&step(composer.clone())).unwrap();
            for s in [[0, 0, 0], [1023, 1023, 1023], [512, 3, 1000]] {
                let want = composer.chroma(s.map(|v| v as u16)).map(u32::from);
                assert_eq!(shader_chroma(&bytes, s), want, "{denom} {int} {s:?}");
            }
        }
    }
}

#[test]
fn only_a_10_bit_base_layer_is_taken() {
    let mut seq = sequence(23, 12);
    seq.bl_bit_depth_minus8 = 0;
    let one = || {
        vec![Piece::Polynomial {
            order_minus1: 0,
            coefs: vec![Coef::default(), Coef { int: 1, frac: 0 }],
        }]
    };
    let f = Frame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots: [vec![0, 255], vec![0, 255], vec![0, 255]],
        nlq_header: None,
        pieces: [one(), one(), one()],
        nlq: None,
    };
    let composer = Composer::new(&seq, &f).unwrap();
    assert!(params(&step(composer)).is_err());
    assert_eq!(TABLES, 176);
}
