use super::*;

/// A default tag in French, holding `children`.
fn french(name: &str, children: Vec<SimpleTag>) -> SimpleTag {
    SimpleTag {
        name: name.to_owned(),
        language: "fr".to_owned(),
        older_language: Some("fre".to_owned()),
        default: true,
        default_flag: Some(true),
        value: TagValue::String("v".to_owned()),
        children,
    }
}

#[test]
fn names_that_double_at_each_level_stay_within_the_limits() {
    // Each level comes once under both of its parent's names, so thirty levels would name a
    // thousand million tags.
    let deep = (0..30).fold(french("A", Vec::new()), |inner, _| french("A", vec![inner]));
    let limits = Limits {
        max_allocation: 100_000,
        ..Limits::default()
    };
    let mut named = Named {
        limits: &limits,
        bytes: 0,
        tags: Vec::new(),
    };
    assert!(matches!(named.add(&deep, ""), Err(Error::TooLarge { .. })));
    // Two levels are six names, all kept.
    named.bytes = 0;
    named.tags.clear();
    named
        .add(&french("A", vec![french("B", Vec::new())]), "")
        .unwrap();
    let names: Vec<&str> = named.tags.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["A", "A/B", "A/B-fre", "A-fre", "A-fre/B", "A-fre/B-fre"]
    );
}
