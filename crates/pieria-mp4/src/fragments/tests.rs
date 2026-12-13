use super::*;
use crate::movie::tests::{ftyp, mvhd, trak};
use crate::testing::{atom, be, full};

fn trex(track: u32, duration: u32, size: u32, flags: u32) -> Vec<u8> {
    full(
        b"trex",
        0,
        0,
        &be(&[
            &track.to_be_bytes(),
            &1u32.to_be_bytes(),
            &duration.to_be_bytes(),
            &size.to_be_bytes(),
            &flags.to_be_bytes(),
        ]),
    )
}

/// The file's start: a movie with tracks 1 and 2, both fragmented, track 2 with defaults.
fn head() -> Vec<u8> {
    let mvex = atom(
        b"mvex",
        &[trex(1, 0, 0, 0), trex(2, 1024, 10, NON_SYNC)].concat(),
    );
    [
        ftyp(),
        atom(b"moov", &[mvhd(1000, 0), trak(1), trak(2), mvex].concat()),
    ]
    .concat()
}

fn tfhd(flags: u32, track: u32, fields: &[&[u8]]) -> Vec<u8> {
    full(
        b"tfhd",
        0,
        flags,
        &be(&[&track.to_be_bytes(), &fields.concat()]),
    )
}

fn tfdt(version: u8, time: u64) -> Vec<u8> {
    if version == 0 {
        full(b"tfdt", 0, 0, &u32::try_from(time).unwrap().to_be_bytes())
    } else {
        full(b"tfdt", version, 0, &time.to_be_bytes())
    }
}

fn trun(version: u8, flags: u32, count: u32, head_fields: &[&[u8]], samples: &[&[u8]]) -> Vec<u8> {
    full(
        b"trun",
        version,
        flags,
        &be(&[
            &count.to_be_bytes(),
            &head_fields.concat(),
            &samples.concat(),
        ]),
    )
}

fn all(file: &[u8]) -> Result<Vec<FragmentSample>, Error> {
    let limits = Limits::default();
    let movie = crate::read(file, &limits).unwrap();
    fragments(file, &movie, &limits).collect()
}

/// A fragment sample: its track and number, its decode and presentation times, its offset and
/// size, whether it's a sync sample, and its duration.
fn sample(
    track: u32,
    number: u32,
    (dts, pts): (u64, i64),
    (offset, size): (u64, u32),
    sync: bool,
    duration: u32,
) -> FragmentSample {
    FragmentSample {
        track,
        sample: Sample {
            number,
            decode_time: dts,
            presentation_time: pts,
            offset,
            size,
            sync,
        },
        duration,
    }
}

#[test]
fn reads_a_run_with_an_explicit_base_and_the_headers_defaults() {
    // Base 1000, default duration 512, default flags non-sync; the run gives its data offset
    // (16), the first sample's flags (sync), and each sample's size and composition offset.
    let traf = atom(
        b"traf",
        &[
            tfhd(
                BASE_OFFSET | DEFAULT_DURATION | DEFAULT_FLAGS,
                1,
                &[
                    &1000u64.to_be_bytes(),
                    &512u32.to_be_bytes(),
                    &NON_SYNC.to_be_bytes(),
                ],
            ),
            tfdt(1, 2048),
            trun(
                0,
                DATA_OFFSET | FIRST_FLAGS | SIZES | COMPOSITION,
                3,
                &[&16i32.to_be_bytes(), &0u32.to_be_bytes()],
                &[
                    &be(&[&5u32.to_be_bytes(), &1024u32.to_be_bytes()]),
                    &be(&[&6u32.to_be_bytes(), &0u32.to_be_bytes()]),
                    &be(&[&7u32.to_be_bytes(), &512u32.to_be_bytes()]),
                ],
            ),
        ]
        .concat(),
    );
    let file = [head(), atom(b"moof", &traf)].concat();
    assert_eq!(
        all(&file).unwrap(),
        [
            sample(1, 1, (2048, 3072), (1016, 5), true, 512),
            sample(1, 2, (2560, 2560), (1021, 6), false, 512),
            sample(1, 3, (3072, 3584), (1027, 7), false, 512),
        ]
    );
}

#[test]
fn takes_bases_from_the_fragment_and_the_previous_tracks_data() {
    // Track 1 with no base: the movie fragment's start; a signed composition offset in a
    // version 1 run. Track 2 with no base either: where track 1's data ended, and the movie
    // extends atom's defaults (1024 ticks, 10 bytes, non-sync). A second fragment's track 2
    // says its base is its own fragment's start.
    let first = atom(
        b"moof",
        &[
            atom(
                b"traf",
                &[
                    tfhd(
                        DEFAULT_DURATION | DEFAULT_SIZE,
                        1,
                        &[&100u32.to_be_bytes(), &4u32.to_be_bytes()],
                    ),
                    tfdt(0, 0),
                    trun(
                        1,
                        DATA_OFFSET | COMPOSITION,
                        2,
                        &[&200i32.to_be_bytes()],
                        &[&(-100i32).to_be_bytes(), &0i32.to_be_bytes()],
                    ),
                ]
                .concat(),
            ),
            atom(
                b"traf",
                &[
                    tfhd(0, 2, &[]),
                    tfdt(0, 5000),
                    trun(0, DATA_OFFSET, 1, &[&0i32.to_be_bytes()], &[]),
                ]
                .concat(),
            ),
        ]
        .concat(),
    );
    let second = atom(
        b"moof",
        &atom(
            b"traf",
            &[
                tfhd(BASE_IS_MOOF, 2, &[]),
                tfdt(1, 6024),
                trun(
                    0,
                    DATA_OFFSET | DURATIONS,
                    1,
                    &[&40i32.to_be_bytes()],
                    &[&2048u32.to_be_bytes()],
                ),
            ]
            .concat(),
        ),
    );
    let at = u64::try_from(head().len()).unwrap();
    let second_at = at + u64::try_from(first.len()).unwrap();
    let file = [head(), first, second].concat();
    assert_eq!(
        all(&file).unwrap(),
        [
            sample(1, 1, (0, -100), (at + 200, 4), true, 100),
            sample(1, 2, (100, 100), (at + 204, 4), true, 100),
            sample(2, 1, (5000, 5000), (at + 208, 10), false, 1024),
            sample(2, 2, (6024, 6024), (second_at + 40, 10), false, 2048),
        ]
    );
}

#[test]
fn has_nothing_for_a_file_that_isnt_fragmented() {
    let file = [ftyp(), atom(b"moov", &[mvhd(1000, 0), trak(1)].concat())].concat();
    assert!(all(&file).unwrap().is_empty());
}

#[test]
fn refuses_forms_not_observed() {
    let run = |version, flags| trun(version, flags, 0, &[&0i32.to_be_bytes()], &[]);
    for traf in [
        // A run without a data offset, with per-sample flags, or of version 2.
        [tfhd(0, 1, &[]), tfdt(0, 0), trun(0, SIZES, 0, &[], &[])].concat(),
        [tfhd(0, 1, &[]), tfdt(0, 0), run(0, DATA_OFFSET | 0x400)].concat(),
        [tfhd(0, 1, &[]), tfdt(0, 0), run(2, DATA_OFFSET)].concat(),
        // A header saying its duration is empty, a missing decode time, a version 2 one.
        [tfhd(0x1_0000, 1, &[]), tfdt(0, 0), run(0, DATA_OFFSET)].concat(),
        [tfhd(0, 1, &[]), run(0, DATA_OFFSET)].concat(),
        [tfhd(0, 1, &[]), tfdt(2, 0), run(0, DATA_OFFSET)].concat(),
    ] {
        let file = [head(), atom(b"moof", &atom(b"traf", &traf))].concat();
        assert!(
            matches!(all(&file), Err(Error::Unsupported { .. })),
            "{traf:02x?}"
        );
    }
    // A track the movie doesn't have, and a track fragment without its header.
    for traf in [[tfhd(0, 9, &[]), tfdt(0, 0)].concat(), tfdt(0, 0)] {
        let file = [head(), atom(b"moof", &atom(b"traf", &traf))].concat();
        assert!(matches!(all(&file), Err(Error::Invalid { .. })));
    }
}

#[test]
fn keeps_to_the_limit_on_samples() {
    let traf = atom(
        b"traf",
        &[
            tfhd(0, 2, &[]),
            tfdt(0, 0),
            trun(0, DATA_OFFSET, u32::MAX, &[&0i32.to_be_bytes()], &[]),
        ]
        .concat(),
    );
    let file = [head(), atom(b"moof", &traf)].concat();
    assert!(matches!(all(&file), Err(Error::TooLarge { .. })));
}

#[test]
fn refuses_a_fragment_listing_more_samples_than_the_file_has_bytes() {
    // A million samples of the defaults' size (here none) in a few hundred bytes: within the
    // limit on elements, but no well-formed file lists more samples than it has bytes.
    let run = |count: u32| {
        atom(
            b"traf",
            &[
                tfhd(DEFAULT_SIZE, 1, &[&0u32.to_be_bytes()]),
                tfdt(0, 0),
                trun(0, DATA_OFFSET, count, &[&0i32.to_be_bytes()], &[]),
            ]
            .concat(),
        )
    };
    let file = [
        head(),
        atom(b"moof", &[run(500_000), run(500_000)].concat()),
    ]
    .concat();
    assert!(matches!(all(&file), Err(Error::Invalid { .. })));
    // As many as the file has bytes are read.
    let small = [head(), atom(b"moof", &run(10))].concat();
    assert_eq!(all(&small).unwrap().len(), 10);
}

#[test]
fn only_gives_the_tracks_asked_for() {
    // Track 1's run is stepped over but still ends where track 2's data starts.
    let moof = atom(
        b"moof",
        &[
            atom(
                b"traf",
                &[
                    tfhd(DEFAULT_SIZE, 1, &[&4u32.to_be_bytes()]),
                    tfdt(0, 0),
                    trun(0, DATA_OFFSET, 2, &[&200i32.to_be_bytes()], &[]),
                ]
                .concat(),
            ),
            atom(
                b"traf",
                &[
                    tfhd(0, 2, &[]),
                    tfdt(0, 5000),
                    trun(0, DATA_OFFSET, 1, &[&0i32.to_be_bytes()], &[]),
                ]
                .concat(),
            ),
        ]
        .concat(),
    );
    let at = u64::try_from(head().len()).unwrap();
    let file = [head(), moof].concat();
    let limits = Limits::default();
    let movie = crate::read(&file[..], &limits).unwrap();
    let given: Vec<FragmentSample> = fragments(&file[..], &movie, &limits)
        .only(&[2])
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        given,
        [sample(2, 1, (5000, 5000), (at + 208, 10), false, 1024)]
    );
}
