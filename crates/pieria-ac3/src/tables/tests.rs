use super::*;

#[test]
fn bands_and_bins_agree() {
    // Table 6.13 is table 6.12 turned around: each bin lies in the band that starts at or below it.
    for (bin, &band) in BAND_OF_BIN.iter().enumerate() {
        let band = usize::from(band);
        assert!(usize::from(BAND_START[band]) <= bin && bin < usize::from(BAND_START[band + 1]));
    }
    // And table 6.12's band sizes: 28 of one bin, then 3, 6, 12 and 24.
    let sizes: Vec<u16> = BAND_START.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(sizes[..28].iter().all(|&s| s == 1));
    assert_eq!(&sizes[28..35], &[3; 7]);
    assert_eq!(&sizes[35..41], &[6; 6]);
    assert_eq!(&sizes[41..45], &[12; 4]);
    assert_eq!(&sizes[45..], &[24; 5]);
}

#[test]
fn spot_values_from_the_specification() {
    assert_eq!(
        (
            LOG_ADD[0],
            LOG_ADD[13],
            LOG_ADD[159],
            LOG_ADD[209],
            LOG_ADD[210]
        ),
        (64, 52, 2, 1, 0)
    );
    assert_eq!(
        (HEARING[0][0], HEARING[1][47], HEARING[2][49]),
        (0x4d0, 0x630, 0x4e0)
    );
    assert_eq!(
        (BAP[0], BAP[31], BAP[54], BAP[55], BAP[63]),
        (0, 10, 14, 15, 15)
    );
}
