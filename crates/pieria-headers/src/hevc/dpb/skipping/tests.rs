use super::*;

fn nal(nal_unit_type: u8) -> NalHeader {
    NalHeader {
        nal_unit_type,
        nuh_layer_id: 0,
        temporal_id: 0,
    }
}

/// Whether each picture in turn is skipped, each one not skipped being begun.
fn skipped(types: &[u8]) -> Vec<bool> {
    let mut skipping = Skipping::new();
    types
        .iter()
        .map(|&t| {
            let skips = skipping.skips(nal(t));
            if !skips {
                skipping.begun();
            }
            skips
        })
        .collect()
}

#[test]
fn skips_what_comes_before_the_first_irap_and_its_rasl_pictures() {
    use NalHeader as N;
    // A stream cut before a CRA picture: the trailing picture before it, then its RASL
    // pictures, go; its RADL and trailing pictures stay; a later CRA's RASL pictures stay.
    let types = [
        N::TRAIL_R,
        N::CRA,
        N::RASL_N,
        N::RASL_R,
        N::RADL_N,
        N::TRAIL_R,
        N::CRA,
        N::RASL_N,
    ];
    assert_eq!(
        skipped(&types),
        [true, false, true, true, false, false, false, false]
    );
    // A BLA picture's RASL pictures always go.
    assert_eq!(
        skipped(&[N::IDR_W_RADL, N::BLA_W_LP, N::RASL_N, N::TRAIL_N]),
        [false, false, true, false]
    );
}
