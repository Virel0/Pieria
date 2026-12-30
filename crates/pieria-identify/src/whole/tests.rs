use super::*;
use crate::frames::{Step, Units};
use crate::testing::{committed, film, full, quick};

fn whole_of(report: crate::Report) -> Whole {
    assert_eq!(report.problem, None);
    report.whole.unwrap()
}

/// Whether each stream reaches the end.
fn reach(w: &Whole) -> Vec<Option<bool>> {
    w.streams.iter().map(|s| s.reaches_end).collect()
}

const SECOND: u64 = 1_000_000_000;

#[test]
fn a_whole_film_is_whole_and_a_cut_one_isnt() {
    let film = film(100, 1000, 100, &[]);
    for w in [quick(&film), full(&film)].map(whole_of) {
        assert_eq!(w.cut_short, Some(false));
        assert_eq!(w.expected_size, Some(film.len() as u64));
        assert_eq!(w.duration_ns, Some(100 * SECOND));
        assert_eq!(w.duration_fits, Some(true));
        assert_eq!(reach(&w), [Some(true); 2]);
        assert_eq!(w.streams[0].end_ns, Some(100 * SECOND));
    }
    let half = whole_of(quick(&film[..film.len() / 2]));
    assert_eq!(half.cut_short, Some(true));
    assert_eq!(half.expected_size, Some(film.len() as u64));
    assert_eq!(half.duration_fits, Some(false));
    assert_eq!(reach(&half), [Some(false); 2]);
}

/// Larger than is stepped through whole, so the ends are found by the cues.
#[test]
fn sound_that_stops_early_is_found_from_the_end() {
    let film = |sound| film(300, 150_000, sound, &[]);
    let all = whole_of(quick(&film(300)));
    assert_eq!(reach(&all), [Some(true); 2]);
    assert!(all.streams.iter().all(|s| s.end_ns == Some(300 * SECOND)));
    // Within the tolerance, which is six seconds here.
    let short = whole_of(quick(&film(296)));
    assert_eq!(reach(&short), [Some(true); 2]);
    let early = film(200);
    let w = whole_of(quick(&early));
    assert_eq!(reach(&w), [Some(true), Some(false)]);
    assert_eq!(w.streams[1].end_ns, None, "only that it isn't near the end");
    assert_eq!(whole_of(full(&early)).streams[1].end_ns, Some(200 * SECOND));
}

#[test]
fn a_header_that_promises_more_doesnt_fit() {
    let mut film = film(100, 1000, 100, &[]);
    // The Duration element: its ID, its size, and a float of milliseconds.
    let at = film
        .windows(3)
        .position(|w| w == [0x44, 0x89, 0x88])
        .unwrap()
        + 3;
    film[at..at + 8].copy_from_slice(&7_200_000f64.to_be_bytes());
    let w = whole_of(quick(&film));
    assert_eq!(w.duration_ns, Some(7200 * SECOND));
    assert_eq!((w.cut_short, w.duration_fits), (Some(false), Some(false)));
    assert_eq!(reach(&w), [Some(false); 2]);
}

#[test]
fn an_index_says_what_a_cut_file_lost() {
    // Its movie atom comes first, as in a file made to be played while it's downloaded.
    let name = "pieria-cli/tests/files/level.mp4";
    let mp4 = committed(name);
    let whole = whole_of(quick(&mp4));
    assert_eq!((whole.cut_short, whole.expected_size), (Some(false), None));
    let moov = mp4.windows(4).position(|w| w == b"moov").unwrap();
    let mdat = mp4.windows(4).position(|w| w == b"mdat").unwrap();
    assert!(moov < mdat);
    let w = whole_of(quick(&mp4[..mdat + (mp4.len() - mdat) / 3]));
    assert_eq!(
        (w.cut_short, w.expected_size),
        (Some(true), Some(mp4.len() as u64))
    );
    let end = whole.streams[0].end_ns;
    assert!(w.streams[0].end_ns < end && end.is_some());

    let avi = committed("pieria-avi/tests/files/h264-mp3.avi");
    assert_eq!(whole_of(quick(&avi)).cut_short, Some(false));
    assert_eq!(
        whole_of(quick(&avi[..avi.len() * 2 / 3])).cut_short,
        Some(true)
    );
}

#[test]
fn an_asf_file_says_how_large_it_is() {
    let asf = committed("pieria-asf/tests/files/h264-aac.wmv");
    for w in [quick(&asf), full(&asf)].map(whole_of) {
        assert_eq!(w.cut_short, Some(false));
        assert_eq!(w.expected_size, Some(asf.len() as u64));
        assert_eq!(w.duration_fits, Some(true));
        assert_eq!(reach(&w), [Some(true); 2]);
        assert!(w.streams.iter().all(|s| s.end_ns.is_some()));
    }
    let half = whole_of(quick(&asf[..asf.len() / 2]));
    assert_eq!(half.cut_short, Some(true));
    assert_eq!(half.expected_size, Some(asf.len() as u64));
    // One written to a pipe can't say.
    let w = whole_of(quick(&committed("pieria-asf/tests/files/pipe.wmv")));
    assert_eq!((w.cut_short, w.expected_size), (None, None));
    assert_eq!(w.duration_ns, None);
}

/// Files of units after one another end inside one where they're cut, or don't say.
#[test]
fn a_last_unit_that_isnt_whole_is_a_cut() {
    for (name, whole) in [
        ("pieria-cli/tests/files/stills/mpeg2-keys-96x64.ts", None),
        ("pieria-vorbis/tests/files/surround-q3.ogg", Some(false)),
        ("pieria-wavpack/tests/files/clicks.wv", Some(false)),
        ("pieria-mp3/tests/files/joint-12k-cbr24.mp3", Some(false)),
        ("pieria-flac/tests/files/level-0.flac", Some(false)),
    ] {
        let data = committed(name);
        assert_eq!(whole_of(quick(&data)).cut_short, whole, "{name}");
        // Past the tag of 92 bytes after WavPack's blocks.
        let cut = whole_of(quick(&data[..data.len() - 99]));
        assert_eq!(cut.cut_short, Some(true), "{name}");
    }
}

/// Musepack's packets say how long they are, and version 7's frames.
#[test]
fn a_musepack_file_ends_with_its_last_packet_or_frame() {
    let data = committed("pieria-mpc/tests/files/standard.mpc");
    let w = whole_of(quick(&data));
    assert_eq!((w.cut_short, w.duration_fits), (Some(false), Some(true)));
    assert_eq!(w.duration_ns, Some(200_000_000));
    for size in [data.len() - 1, data.len() - 3, data.len() / 2] {
        assert_eq!(
            whole_of(quick(&data[..size])).cut_short,
            Some(true),
            "{size}"
        );
    }
    let old = committed("pieria-mpc/tests/files/sv7.mpc");
    assert_eq!(whole_of(quick(&old)).cut_short, None);
    assert_eq!(whole_of(full(&old)).cut_short, Some(false));
    assert_eq!(whole_of(full(&old[..old.len() / 2])).cut_short, Some(true));
}

/// Monkey's Audio's header says where the frames end, from version 3.98 on.
#[test]
fn a_monkeys_audio_file_says_where_it_ends() {
    let data = committed("pieria-ape/tests/files/tagged.ape");
    let w = whole_of(quick(&data));
    assert_eq!((w.cut_short, w.duration_fits), (Some(false), Some(true)));
    assert_eq!(w.duration_ns, Some(50_000_000));
    // The tag's length, which counts its last 32 bytes, is in them.
    let footer = &data[data.len() - 32..];
    let tag = u32::from_le_bytes(footer[12..16].try_into().unwrap()) as usize;
    let whole = &data[..data.len() - tag];
    assert_eq!(whole_of(quick(whole)).cut_short, Some(false));
    let cut = whole_of(quick(&whole[..whole.len() - 1]));
    assert_eq!(cut.cut_short, Some(true));
    let old = committed("pieria-ape/tests/files/v393-1.ape");
    assert_eq!(whole_of(quick(&old)).cut_short, None);
}

#[test]
fn audio_that_counts_itself_is_counted() {
    let flac = committed("pieria-flac/tests/files/level-0.flac");
    let w = whole_of(quick(&flac));
    assert_eq!(w.duration_fits, Some(true));
    assert_eq!(w.streams[0].end_ns, w.duration_ns);

    let mp3 = committed("pieria-mp3/tests/files/joint-44k-vbr.mp3");
    let w = whole_of(full(&mp3));
    assert_eq!((w.cut_short, w.duration_fits), (Some(false), Some(true)));
    // Without its last frames, but with its last one whole.
    let mut ends = Vec::new();
    crate::frames::walk(&mp3[..], Units::Mpeg, (0, u64::MAX), true, |s| {
        if let Step::Unit { end, .. } = s {
            ends.push(end as usize);
        }
    })
    .unwrap();
    let cut = &mp3[..ends[ends.len() / 2]];
    assert_eq!(whole_of(quick(cut)).cut_short, Some(true));
}

#[test]
fn a_wave_file_says_how_large_it_is() {
    let mut wav = b"RIFF\x24\x10\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data\0\x10\0\0".to_vec();
    wav.resize(44 + 4096, 0);
    let w = whole_of(quick(&wav));
    assert_eq!((w.cut_short, w.expected_size), (Some(false), Some(4140)));
    assert_eq!(whole_of(quick(&wav[..2000])).cut_short, Some(true));
    // As a program that writes to a pipe leaves it.
    wav[4..8].fill(0xFF);
    let w = whole_of(quick(&wav));
    assert_eq!((w.cut_short, w.expected_size), (None, None));
}

/// The header alone, with padding that would run past the file's end.
#[test]
fn a_flac_file_cut_in_its_header_is_cut() {
    let flac = committed("pieria-flac/tests/files/level-0.flac");
    // The mark, then the 38 bytes of stream information, no longer the last block.
    let mut cut = flac[..42].to_vec();
    cut[4] = 0;
    cut.extend([0x81, 0, 0x10, 0]);
    cut.extend([0; 100]);
    for report in [quick(&cut), full(&cut)] {
        let whole = whole_of(report);
        assert_eq!(whole.cut_short, Some(true));
        assert_eq!(whole.streams[0].end_ns, None);
    }
}
