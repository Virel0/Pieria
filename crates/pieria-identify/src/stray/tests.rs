use super::*;
use crate::report::Report;
use crate::testing::{committed, film, full, quick};

/// Bytes that are no file.
fn junk(len: usize) -> Vec<u8> {
    // It starts at one, as the first of these is a zero.
    (1..=len as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect()
}

/// The start of a small Windows program that does nothing.
fn program() -> Vec<u8> {
    let mut data = vec![0; 200];
    data[..2].copy_from_slice(b"MZ");
    data[60] = 128;
    data[128..130].copy_from_slice(b"PE");
    data
}

fn found(r: &Report) -> Vec<(Place, u64, u64, Kind)> {
    let blocks = r.unaccounted.as_ref().unwrap();
    blocks
        .iter()
        .map(|b| (b.place, b.at, b.size, b.kind))
        .collect()
}

/// What the quick and the full report both find in `file`.
fn both(file: &[u8]) -> Vec<(Place, u64, u64, Kind)> {
    let (quick, full) = (quick(file), full(file));
    for r in [&quick, &full] {
        let whole = r.whole.as_ref().unwrap();
        assert_ne!(whole.cut_short, Some(true), "more of it isn't less");
    }
    assert_eq!(found(&quick), found(&full));
    found(&quick)
}

fn holes(r: &Report) -> Vec<(u64, u64)> {
    let empty = r.empty.as_ref().unwrap();
    empty.iter().map(|e| (e.at, e.size)).collect()
}

/// A film whose segment goes on to the end of the file, with `more` after its last element.
fn film_with(more: &[&[u8]]) -> (Vec<u8>, u64) {
    let mut film = film(20, 1000, 20, &[]);
    let segment = film
        .windows(4)
        .position(|w| w == [0x18, 0x53, 0x80, 0x67])
        .unwrap();
    film[segment + 4..segment + 12].copy_from_slice(&[1, 255, 255, 255, 255, 255, 255, 255]);
    let at = film.len() as u64;
    film.extend(more.concat());
    (film, at)
}

/// A Matroska element or an MP4 atom of `kind` around `body`.
fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u64 | 1 << 56).to_be_bytes();
    [id, &size, body].concat()
}
fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u32 + 8).to_be_bytes();
    [&size[..], kind, body].concat()
}

#[test]
fn a_film_with_nothing_else_in_it_has_nothing_to_say() {
    let film = film(100, 1000, 100, &[]);
    assert_eq!(both(&film), []);
    assert_eq!(
        (holes(&quick(&film)), holes(&full(&film))),
        (vec![], vec![])
    );
}

#[test]
fn blocks_before_and_after_a_film() {
    let film = film(20, 1000, 20, &[]);
    let (len, more) = (film.len() as u64, junk(70_000));
    let around = [&more[..], &film, &more].concat();
    let want = [
        (Place::Before, 0, 70_000, Kind::Unknown),
        (Place::After, 70_000 + len, 70_000, Kind::Unknown),
    ];
    assert_eq!(both(&around), want);
    // A small one only if it's a file that has no place there.
    assert_eq!(both(&[&film[..], &more[..9000]].concat()), []);
    assert_eq!(both(&[&film[..], &[0; 70_000]].concat()), []);
    let small = [&film[..], b"Rar!\x1A\x07\x01\0", &more[..100]].concat();
    assert_eq!(both(&small), [(Place::After, len, 108, Kind::Rar)]);
    let late = [&film[..], &[0; 500], &program()].concat();
    assert_eq!(
        both(&late),
        [(Place::After, len, 700, Kind::WindowsProgram)]
    );
}

#[test]
fn blocks_inside_a_matroska_film() {
    let more = junk(70_000);
    let hidden = element(&[0xEC], &program());
    let (film, at) = film_with(&[&hidden]);
    // The Void's 9 bytes of header come before its data.
    assert_eq!(
        both(&film),
        [(Place::Padding, at + 9, 200, Kind::WindowsProgram)]
    );
    let (film, _) = film_with(&[&element(&[0xEC], &[0; 70_000])]);
    assert_eq!(both(&film), []);
    let (film, at) = film_with(&[&element(&[0x42, 0], &more)]);
    assert_eq!(
        both(&film),
        [(Place::UnknownPart, at, 70_010, Kind::Unknown)]
    );

    let cluster = |track: u8, data: &[u8]| {
        let block = element(&[0xA3], &[&[0x80 | track, 0, 0, 0x80], data].concat());
        element(
            &[0x1F, 0x43, 0xB6, 0x75],
            &[element(&[0xE7], &[25]), block].concat(),
        )
    };
    let (film, at) = film_with(&[&cluster(9, &more), &cluster(1, &[1; 50])]);
    // Its block starts after the cluster's 12 bytes of header and 10 of time.
    let undeclared = (Place::UndeclaredStream, at + 22, 70_013, Kind::Unknown);
    assert_eq!(both(&film), [undeclared]);
    let (film, at) = film_with(&[&more, &cluster(1, &[1; 50])]);
    assert_eq!(both(&film), [(Place::Between, at, 70_000, Kind::Unknown)]);
}

#[test]
fn blocks_inside_an_mp4_file() {
    let mp4 = committed("pieria-cli/tests/files/level.mp4");
    let (at, more) = (mp4.len() as u64, junk(70_000));
    let with = |atoms: &[Vec<u8>]| [&mp4[..], &atoms.concat()].concat();
    assert_eq!(both(&mp4), []);
    let free = with(&[atom(b"free", &program()), atom(b"free", &[0; 70_000])]);
    assert_eq!(
        both(&free),
        [(Place::Padding, at + 8, 200, Kind::WindowsProgram)]
    );
    let old = [&[0, 0, 0, 108][..], b"mvhd", &more].concat();
    assert_eq!(
        both(&with(&[atom(b"free", &old)])),
        [],
        "a movie atom let go"
    );
    let own = |body: &[u8]| atom(b"uuid", &[&[7; 16], body].concat());
    let uuid = with(&[own(&more), own(&program())]);
    let want = (
        Place::UnknownPart,
        at + 70_024 + 24,
        200,
        Kind::WindowsProgram,
    );
    assert_eq!(both(&uuid), [want]);
    let odd = with(&[atom(b"oddx", &more), more.clone()]);
    let want = [
        (Place::UnknownPart, at, 70_008, Kind::Unknown),
        (Place::After, at + 70_008, 70_000, Kind::Unknown),
    ];
    assert_eq!(both(&odd), want);
    let last = [&mp4[..], &program()].concat();
    assert_eq!(both(&last), [(Place::After, at, 200, Kind::WindowsProgram)]);
}

#[test]
fn media_data_no_sample_covers() {
    // The media data with more after its last sample.
    let longer = |file: &[u8]| {
        let mdat = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
        let end = mdat + u32::from_be_bytes(*file[mdat..].first_chunk().unwrap()) as usize;
        let mut out = [&file[..end], &junk(70_000), &file[end..]].concat();
        let size = (end - mdat) as u32 + 70_000;
        out[mdat..mdat + 4].copy_from_slice(&size.to_be_bytes());
        (out, end as u64)
    };
    let (mp4, at) = longer(&committed("pieria-cli/tests/files/level.mp4"));
    assert_eq!(both(&mp4), [(Place::MediaData, at, 70_000, Kind::Unknown)]);
    // Sound whose samples' sizes are given as 1 doesn't say how much of it is its own.
    let (old, _) = longer(&committed(
        "pieria-probe/tests/files/bit-rates-pcm-size1.mov",
    ));
    assert_eq!(both(&old), []);
}

#[test]
fn blocks_inside_riff_files() {
    let avi = committed("pieria-avi/tests/files/h264-mp3.avi");
    let more = junk(70_000);
    let chunk = |id: &[u8; 4], body: &[u8]| {
        let size = (body.len() as u32).to_le_bytes();
        [&id[..], &size, body].concat()
    };
    // `file` with its one part made to take in what follows it.
    let within = |file: &[u8], chunks: &[u8]| {
        let mut out = [file, chunks].concat();
        let size = (out.len() as u32 - 8).to_le_bytes();
        out[4..8].copy_from_slice(&size);
        out
    };
    let at = avi.len() as u64;
    assert_eq!(both(&avi), []);
    let after = both(&[&avi[..], &more].concat());
    assert_eq!(after, [(Place::After, at, 70_000, Kind::Unknown)]);
    let junk_chunk = within(&avi, &chunk(b"JUNK", &program()));
    assert_eq!(
        both(&junk_chunk),
        [(Place::Padding, at + 8, 200, Kind::WindowsProgram)]
    );
    let odd = within(&avi, &chunk(b"oddx", &more));
    assert_eq!(
        both(&odd),
        [(Place::UnknownPart, at, 70_008, Kind::Unknown)]
    );

    let mut wav = b"RIFF\x24\x10\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data\0\x10\0\0".to_vec();
    wav.resize(4140, 0);
    assert_eq!(both(&wav), []);
    let odd = within(&wav, &chunk(b"oddx", &more));
    assert_eq!(
        both(&odd),
        [(Place::UnknownPart, 4140, 70_008, Kind::Unknown)]
    );
    assert_eq!(quick(&wav).empty, None, "silence is zeros too");
}

/// Large enough that only the start and the end are read by default, and the place where the
/// packets stop has to be looked for.
#[test]
fn where_units_stop_is_found() {
    let one = committed("pieria-cli/tests/files/stills/mpeg2-keys-96x64.ts");
    let ts = one.repeat(5_000_000 / one.len());
    let more = junk(3_000_000);
    let at = ts.len() as u64;
    assert_eq!(both(&ts), []);
    let after = [&ts[..], &more].concat();
    assert_eq!(both(&after), [(Place::After, at, 3_000_000, Kind::Unknown)]);
    let between = [&ts[..], &more[..100_000], &ts].concat();
    let want = [(Place::Between, at, 100_000, Kind::Unknown)];
    assert_eq!(found(&full(&between)), want);

    let asf = committed("pieria-asf/tests/files/h264-aac.wmv");
    let at = asf.len() as u64;
    assert_eq!(both(&asf), []);
    let after = [&asf[..], &more].concat();
    assert_eq!(both(&after), [(Place::After, at, 3_000_000, Kind::Unknown)]);

    let flac = committed("pieria-flac/tests/files/level-0.flac");
    let at = flac.len() as u64;
    let after = [&flac[..], &more].concat();
    assert_eq!(both(&after), [(Place::After, at, 3_000_000, Kind::Unknown)]);
}

#[test]
fn a_music_files_tags_are_its_own() {
    let mp3 = committed("pieria-mp3/tests/files/joint-44k-vbr.mp3");
    let picture = junk(100_000);
    let mut ape = b"APETAGEX\xD0\x07\0\0".to_vec();
    ape.extend((picture.len() as u32 + 32).to_le_bytes());
    ape.extend([1, 0, 0, 0, 0, 0, 0, 0xA0, 0, 0, 0, 0, 0, 0, 0, 0]);
    ape.extend(&picture);
    ape.extend([0; 32]);
    let id3 = [&b"TAG"[..], &[b' '; 125]].concat();
    assert_eq!(both(&[&mp3[..], &ape, &id3].concat()), []);
    let more = [&mp3[..], &ape, &picture].concat();
    let at = (mp3.len() + ape.len()) as u64;
    assert_eq!(both(&more), [(Place::After, at, 100_000, Kind::Unknown)]);
}

#[test]
fn zeros_where_data_should_be() {
    let mut film = film(60, 100_000, 60, &[]);
    let len = film.len();
    film[1_000_100..3_500_000].fill(0);
    let hole = (1_000_100, 2_499_900);
    assert_eq!(holes(&full(&film)), [hole]);
    assert_eq!(
        holes(&quick(&film)),
        [],
        "in the middle, only a full look finds it"
    );
    film[4_000_000..].fill(0);
    let end = (4_000_000, len as u64 - 4_000_000);
    assert_eq!(holes(&full(&film)), [hole, end]);
    assert_eq!(holes(&quick(&film)), [end]);

    let (padded, _) = film_with(&[&element(&[0xEC], &[0; 3_000_000])]);
    assert_eq!(
        (holes(&quick(&padded)), holes(&full(&padded))),
        (vec![], vec![])
    );
}

#[test]
fn zeros_that_fill_most_of_a_file_are_measured() {
    for start in [0, 1, 700_000, 3_000_001] {
        let mut file = vec![0; 80_000_000];
        file[..start].fill(0xAB);
        let want = (start as u64, (80_000_000 - start) as u64);
        assert_eq!(holes(&quick(&file)), [want]);
        assert_eq!(holes(&full(&file)), [want]);
    }
    assert_eq!(holes(&quick(&[0; 5000])), []);
}
