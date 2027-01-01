use super::*;

const LENGTH: Option<u64> = Some(90 * MINUTE);

/// A track with a line at each of these seconds.
fn track(codec: Codec, seconds: impl Iterator<Item = u64>) -> Track {
    let mut track = Track {
        stream: 1,
        codec,
        id: 1,
        counted: Counted::Passages,
        entries: Vec::new(),
        look: Look::default(),
        unread: None,
    };
    track.fill(seconds.map(|s| Entry {
        at_ms: s * 1000,
        from: From::Nowhere,
    }));
    track
}

fn judged(track: Track) -> (SubtitleTrack, [Option<Reason>; 2]) {
    judge(&[track], LENGTH).remove(0)
}

#[test]
fn pictures_are_judged_by_when_they_come() {
    // A Blu-ray's subtitle is an entry to show it and one to clear it.
    let talk = (0..80).flat_map(|m| [5, 8, 20, 22, 40, 43].map(|s| m * 60 + s));
    let (n, _) = judged(track(Codec::Pgs, talk));
    assert_eq!((n.lines, n.minutes_with_lines), (240, 80));
    assert_eq!((n.after_start, n.dialogue), (Some(true), Some(true)));
    // One in a minute, all through the film, isn't talk; nor is it told to be signs.
    let (n, why) = judged(track(Codec::Pgs, (0..80).map(|m| m * 60)));
    assert_eq!((n.dialogue, why[1]), (None, Some(Reason::Unclear)));
}

#[test]
fn lines_that_couldnt_be_read_dont_make_styled_ones_dialogue() {
    let talk = || (0..80).flat_map(|m| [5, 20, 40].map(|s| m * 60 + s));
    assert_eq!(judged(track(Codec::SubRip, talk())).0.dialogue, Some(true));
    let mut unread = track(Codec::Ass, talk());
    unread.unread = Some(Reason::Bytes);
    let (n, why) = judged(unread);
    assert_eq!((n.dialogue, why[1]), (None, Some(Reason::Bytes)));
    assert_eq!(n.after_start, Some(true));
}

#[test]
fn blank_lines_hold_nothing() {
    let mut blank = track(Codec::SubRip, (0..80).flat_map(|m| [m * 60, m * 60 + 9]));
    blank.look = Look {
        read: 16,
        blank: 16,
        minutes: 16,
        ..Look::default()
    };
    let (_, why) = judged(blank);
    assert_eq!(why, [Some(Reason::Empty); 2]);
}

#[test]
fn a_track_of_few_lines_beside_one_of_many_isnt_the_dialogue() {
    let talk = track(
        Codec::SubRip,
        (0..80).flat_map(|m| [5, 20, 40].map(|s| m * 60 + s)),
    );
    let forced = || track(Codec::SubRip, [600, 604, 2000, 4000].into_iter());
    let both = judge(&[talk, forced()], LENGTH);
    assert_eq!(both[1].0.dialogue, Some(false));
    assert_eq!(both[1].1, [None, None]);
    // Alone it may be all a film of few words has.
    assert_eq!(judged(forced()).0.dialogue, None);
}

#[test]
fn a_short_film_and_one_without_an_index_arent_judged() {
    let lines = || track(Codec::SubRip, [5, 20].into_iter());
    let short = judge(&[lines()], Some(4 * MINUTE)).remove(0);
    assert_eq!(short.1, [Some(Reason::Short); 2]);
    let mut passing = lines();
    passing.counted = Counted::Passages;
    assert_eq!(judged(passing).1, [Some(Reason::NoIndex); 2]);
}

#[test]
fn lines_are_counted_between_two_times() {
    let lines = Lines::of(vec![1000, 2000, 2000, 3000]);
    assert_eq!(lines.within(1000, 3000), 3);
    assert_eq!(lines.within(1001, 2000), 0);
    assert_eq!(lines.within(0, u64::MAX), 4);
    assert_eq!(lines.within(5, 4), 0);
}
