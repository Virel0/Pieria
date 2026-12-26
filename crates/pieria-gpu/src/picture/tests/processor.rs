//! `pieria-scale`, which scales on the processor, beside the shader's maths.

use super::*;

/// How `s` is asked of `pieria-scale`.
fn asked(s: &Settings) -> pieria_scale::Settings {
    pieria_scale::Settings {
        input: s.input.size,
        output: s.output.size,
        depth: s.input.bit_depth,
        full_range: s.input.full_range,
        siting: [s.input.siting, s.output.siting].map(Siting::offset),
        filter: match s.filter {
            Filter::Bilinear => pieria_scale::Filter::Bilinear,
            Filter::Bicubic => pieria_scale::Filter::Bicubic,
        },
        colour: match s.colour {
            Colour::Keep => pieria_scale::Colour::Keep,
            Colour::Matrix { from, to } => {
                let [from, to] = [from, to].map(|m| {
                    let [kr, kb] = m.coefficients();
                    pieria_scale::Matrix { kr, kb }
                });
                pieria_scale::Colour::Matrix { from, to }
            }
            Colour::ToneMap { .. } => panic!("not tried"),
        },
    }
}

/// The luma and chroma samples of an 8-bit picture made as `s` says that are further apart than
/// the shader's maths has them: the largest difference, and the samples that differ and all.
fn apart(s: &Settings, picture: &[u8]) -> (u16, [usize; 2]) {
    let mut scaler = pieria_scale::Scaler::new(&asked(s), &Limits::default()).unwrap();
    let mut made = Vec::new();
    scaler.picture(picture, &mut made).unwrap();
    let exact = run(s, picture);
    let most = largest_difference(&s.output, &exact, &made);
    let differ = exact.iter().zip(&made).filter(|(a, b)| a != b).count();
    (most.into_iter().max().unwrap(), [differ, exact.len()])
}

#[test]
fn the_processors_scaler_agrees_with_the_shaders_maths() {
    let (mut tried, mut samples, mut apart) = (0, 0, 0);
    for (n, (input, output)) in [
        ([96, 54], [64, 36]),
        ([96, 54], [96, 54]),
        ([128, 72], [40, 22]),
        ([64, 48], [8, 6]),
        ([63, 47], [42, 30]),
        ([40, 24], [64, 50]),
        ([33, 21], [17, 21]),
    ]
    .into_iter()
    .enumerate()
    {
        for depth in [8, 10] {
            for full in [false, true] {
                for filter in [Filter::Bilinear, Filter::Bicubic] {
                    let siting = Siting::from_type(n as u8 % 6).unwrap();
                    let input = Layout {
                        siting,
                        ..layout(input, depth, full)
                    };
                    let output = Layout {
                        siting,
                        ..layout(output, 8, full)
                    };
                    let s = Settings {
                        filter,
                        ..settings(input, output)
                    };
                    let picture = noise(&input, 1 + n as u32);
                    let limits = Limits::default();
                    let mut scaler = pieria_scale::Scaler::new(&asked(&s), &limits).unwrap();
                    let mut scaled = Vec::new();
                    scaler.picture(&picture, &mut scaled).unwrap();
                    let exact = run(&s, &picture);
                    let most = largest_difference(&output, &exact, &scaled);
                    assert!(most.iter().all(|&d| d <= 1), "{s:?}: {most:?}");
                    samples += exact.len();
                    apart += exact.iter().zip(&scaled).filter(|(a, b)| a != b).count();
                    tried += 1;
                }
            }
        }
    }
    assert_eq!(tried, 56);
    // On noise, one sample in several hundred lies so near the middle of two values.
    assert!(apart * 200 < samples, "{apart} of {samples}");
}

#[test]
fn the_processors_change_of_matrix_agrees_with_the_shaders_maths() {
    let (mut tried, mut samples, mut differ) = (0, 0, 0);
    for (n, (input, output)) in [
        ([96, 54], [64, 36]),
        ([96, 54], [96, 54]),
        ([64, 48], [8, 6]),
        ([63, 47], [42, 30]),
        ([33, 21], [40, 24]),
    ]
    .into_iter()
    .enumerate()
    {
        for (from, to) in [
            (Matrix::Bt2020, Matrix::Bt709),
            (Matrix::Bt601, Matrix::Bt709),
            (Matrix::Bt709, Matrix::Bt601),
        ] {
            for (depth, full) in [(8, false), (8, true), (10, false), (10, true)] {
                let siting = Siting::from_type(n as u8 % 6).unwrap();
                let laid = |size, depth| Layout {
                    siting,
                    ..layout(size, depth, full)
                };
                let s = Settings {
                    colour: Colour::Matrix { from, to },
                    ..settings(laid(input, depth), laid(output, 8))
                };
                let picture = noise(&s.input, 1 + n as u32);
                let (most, [d, all]) = apart(&s, &picture);
                assert!(most <= 1, "{s:?}: {most}");
                (samples, differ, tried) = (samples + all, differ + d, tried + 1);
            }
        }
    }
    assert_eq!(tried, 60);
    assert!(differ * 100 < samples, "{differ} of {samples}");
}
