use super::*;

#[test]
fn every_line_is_written_whatever_the_blocks_bands() {
    // Mixed blocks at 8 kHz, the last table, are refused before they get here.
    let tables = LONG_EDGES.len();
    let blocks = [(0, false), (1, false), (2, false), (3, false), (2, true)];
    for (rate_table, (block_type, mixed)) in
        (0..tables).flat_map(|t| blocks.into_iter().map(move |b| (t, b)))
    {
        if mixed && rate_table == tables - 1 {
            continue;
        }
        let g = Granule {
            global_gain: 210,
            block_type,
            mixed,
            ..Granule::default()
        };
        for top in [0, 1, 36, 37, 300, 576] {
            let mut lines = [f32::NAN; 576];
            let bands = Bands::of(rate_table);
            dequantize(
                &[1; 576],
                top,
                &g,
                &ScaleFactors::default(),
                &bands,
                &mut lines,
            );
            for (k, &v) in lines.iter().enumerate() {
                let want = if k < top { 1.0 } else { 0.0 };
                assert_eq!(
                    v, want,
                    "line {k} of {top}, table {rate_table}, block {block_type}"
                );
            }
        }
    }
}

#[test]
fn signed_powers_are_the_powers_with_their_signs() {
    let signed = signed_powers();
    assert_eq!(signed.len(), 2 * MOST + 1);
    for (q, p) in powers().iter().enumerate() {
        assert_eq!(signed[MOST + q].to_bits(), p.to_bits());
        assert_eq!(signed[MOST - q], -p);
    }
}
