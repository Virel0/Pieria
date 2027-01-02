use super::*;

/// A sum of passages whose bits are as alike as this.
fn sum(bits: &[(usize, f32)], spoken: usize) -> Sum {
    let bits: Vec<f32> = bits.iter().flat_map(|&(n, b)| vec![b; n]).collect();
    Sum {
        bits,
        passages: 5,
        spoken,
        later: vec![-2, 0, 0, 0, 1],
    }
}

fn same(bits: &[(usize, f32)], spoken: usize, indexed: bool) -> Result<bool, Reason> {
    let (pair, why) = sum(bits, spoken).pair([1, 2], None, indexed);
    pair.same.ok_or_else(|| why.unwrap())
}

#[test]
fn two_tracks_are_the_same_only_where_somebody_speaks() {
    let alike = [(70, 0.98)];
    assert_eq!(same(&alike, 3, true), Ok(true));
    assert_eq!(same(&alike, 2, true), Err(Reason::NoSpeech));
    // Pauses are weaker evidence than lines.
    assert_eq!(same(&alike, 3, false), Err(Reason::NoSpeech));
    assert_eq!(same(&alike, 4, false), Ok(true));
    assert_eq!(same(&[(20, 0.98)], 5, true), Err(Reason::Short));
    assert_eq!(same(&[], 0, true), Err(Reason::Empty));
}

#[test]
fn what_lies_between_is_left_open() {
    assert_eq!(same(&[(66, 0.98), (4, 0.8)], 5, true), Err(Reason::Unclear));
    // Music that is shared, and a few words that aren't.
    assert_eq!(same(&[(68, 0.99), (2, 0.1)], 5, true), Err(Reason::Unclear));
    assert_eq!(same(&[(60, 0.99), (10, 0.1)], 5, true), Ok(false));
    assert_eq!(same(&[(3, 0.1)], 5, true), Err(Reason::Unclear));
}

#[test]
fn a_reason_that_kept_a_track_from_being_heard_comes_first() {
    let (pair, why) = sum(&[(10, 0.99)], 1).pair([1, 2], Some(Reason::Bytes), true);
    assert_eq!((pair.same, why), (None, Some(Reason::Bytes)));
    // It doesn't undo what was heard.
    let (pair, why) = sum(&[(10, 0.1)], 1).pair([1, 2], Some(Reason::Bytes), true);
    assert_eq!((pair.same, why), (Some(false), None));
    let (pair, why) = sum(&[(10, 0.0)], 1).pair([1, 2], Some(Reason::Silent), true);
    assert_eq!((pair.same, why), (None, Some(Reason::Silent)));
}
