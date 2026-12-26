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
    }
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
