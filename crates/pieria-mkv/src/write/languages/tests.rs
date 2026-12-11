use super::*;

#[test]
fn the_table_is_sorted_complete_and_one_to_one() {
    assert!(CODES.windows(2).all(|w| w[0].0 < w[1].0));
    let mut threes: Vec<&str> = CODES.iter().map(|(_, three)| *three).collect();
    threes.sort_unstable();
    threes.dedup();
    assert_eq!(threes.len(), 184);
    let lower = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase());
    assert!(
        CODES
            .iter()
            .all(|(two, three)| two.len() == 2 && three.len() == 3 && lower(two) && lower(three))
    );
}

#[test]
fn gives_bibliographic_codes() {
    for (two, three) in [
        ("en", "eng"),
        ("fr", "fre"),
        ("de", "ger"),
        ("zh", "chi"),
        ("ja", "jpn"),
        ("aa", "aar"),
        ("zu", "zul"),
    ] {
        assert_eq!(iso639_2(two), Some(three), "{two}");
    }
    for unknown in ["xx", "EN", "e", "eng", ""] {
        assert_eq!(iso639_2(unknown), None, "{unknown}");
    }
}
