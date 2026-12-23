//! Synthetic map and packet checks. Use the Main 10 PQ sequence from
//! the equally sized HDR fixture to make the transfer unambiguous.
use super::*;

const BASE: &str = "--dolby-vision-base";

fn pq(mut movie: Vec<u8>) -> Vec<u8> {
    let donor = fixture("hevc-hdr.mp4");
    let config = body(&donor, b"hvcC");
    let old = body(&movie, b"hvcC").len();
    let delta = config.len() - old;
    let at = movie.windows(4).position(|w| w == b"hvcC").unwrap();
    let mut changed = 0;
    for atom in [
        b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", b"hvc1", b"dvh1", b"hvcC",
    ] {
        if let Some(pos) = movie[..at + 4].windows(4).position(|w| w == atom) {
            let size = u32::from_be_bytes(movie[pos - 4..pos].try_into().unwrap());
            movie[pos - 4..pos]
                .copy_from_slice(&(size + u32::try_from(delta).unwrap()).to_be_bytes());
            changed += 1;
        }
    }
    assert_eq!(changed, 8);
    movie.splice(at + 4..at + 4 + old, config.iter().copied());
    movie
}

#[test]
fn plain_hevc_keeps_the_validated_base_and_drops_only_vision_units() {
    for movie in [pq(fixture("dolby-vision-81.mp4")), pq(paired_layers())] {
        let init = serve(&["init-source", "0", "none", BASE], &movie);
        assert!(init.windows(4).any(|b| b == b"hvc1"));
        assert!(
            !init
                .windows(4)
                .any(|b| matches!(b, b"dvh1" | b"dvvC" | b"dvcC"))
        );
        assert_eq!(body(&init, b"colr"), b"nclx\0\x09\0\x10\0\x09\0");
        let args = ["fragment-source", "0", "none", "first", "end", "1", BASE];
        let fragment = serve(&args, &movie);
        assert_eq!(serve(&args, &movie), fragment);
        let source = pieria_headers::nal::length_prefixed(body(&movie, b"mdat"), 4).unwrap();
        let base = source
            .iter()
            .copied()
            .filter(|u| u[0] >> 1 < 62)
            .collect::<Vec<_>>();
        assert_eq!(
            pieria_headers::nal::length_prefixed(body(&fragment, b"mdat"), 4).unwrap(),
            base
        );
    }
}

#[test]
fn no_base_when_unsignalled_malformed_or_incompatible() {
    let mut damaged = pq(fixture("dolby-vision-81.mp4"));
    let first = damaged.windows(2).position(|w| w == [124, 1]).unwrap();
    damaged[first + 1] = 0;
    let mut mismatch = pq(fixture("dolby-vision-81.mp4"));
    let config = mismatch.windows(4).position(|w| w == b"dvvC").unwrap();
    mismatch[config + 8] = 0x40;
    for file in [
        fixture("dolby-vision-81.mp4"),
        fixture("hevc-hdr.mp4"),
        pq(fixture("dolby-vision-7-mel.mp4")),
        damaged,
        mismatch,
    ] {
        assert!(exchange(&["init-source", "0", "none", BASE], &file).is_err());
        assert!(
            exchange(
                &["fragment-source", "0", "none", "first", "end", "1", BASE],
                &file
            )
            .is_err()
        );
    }
}

// Replace the MEL fixture's five-byte placeholder enhancement payloads
// with wrapped copies of its base pictures and sync parameter sets. This
// fixture has one contiguous chunk before moov, so stco stays unchanged.
fn paired_layers() -> Vec<u8> {
    fn push(out: &mut Vec<u8>, header: &[u8], unit: &[u8]) {
        let len = u32::try_from(header.len() + unit.len()).unwrap();
        out.extend(len.to_be_bytes());
        out.extend_from_slice(header);
        out.extend_from_slice(unit);
    }
    let source = fixture("dolby-vision-7-mel.mp4");
    let cfg = pieria_headers::config::parse_hevc_config(body(&source, b"hvcC")).unwrap();
    let mdat = source.windows(4).position(|w| w == b"mdat").unwrap();
    let mut out = source[..mdat + 4].to_vec();
    let mut tail = source[mdat + 4 + body(&source, b"mdat").len()..].to_vec();
    let sizes = tail.windows(4).position(|w| w == b"stsz").unwrap() + 16;
    let units = pieria_headers::nal::length_prefixed(body(&source, b"mdat"), 4).unwrap();
    assert_eq!(units.len(), 3 * 12);
    for (i, frame) in units.as_chunks::<3>().0.iter().enumerate() {
        let before = out.len();
        push(&mut out, &[], frame[0]);
        if matches!(frame[0][0] >> 1, 20 | 21) {
            for kind in 32..=34 {
                push(&mut out, &[126, 1], cfg.units(kind).next().unwrap());
            }
        }
        push(&mut out, &[126, 1], frame[0]);
        push(&mut out, &[], frame[2]);
        let at = sizes + i * 4;
        let size = u32::try_from(out.len() - before).unwrap();
        tail[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    let size = u32::try_from(out.len() - mdat + 4).unwrap();
    out[mdat - 4..mdat].copy_from_slice(&size.to_be_bytes());
    out.extend(tail);
    out
}

#[test]
fn profile_7_conversion_is_explicit_and_rewrites_both_map_and_pictures() {
    let file = paired_layers();
    let get = |flag| {
        serve(
            &["fragment-source", "0", "none", "first", "end", "1", flag],
            &file,
        )
    };
    let native = get("--dolby-vision");
    assert_eq!(body(&native, b"mdat"), body(&file, b"mdat"));
    let init = serve(&["init-source", "0", "none", "--dolby-vision-81"], &file);
    let frag = get("--dolby-vision-81");
    let source = pieria_headers::nal::length_prefixed(body(&file, b"mdat"), 4).unwrap();
    let mut base = source.iter().filter(|u| (u[0] >> 1) < 32);
    let mut rpu = source.iter().filter(|u| (u[0] >> 1) == 62);
    let units = pieria_headers::nal::length_prefixed(body(&frag, b"mdat"), 4).unwrap();
    assert_eq!(units.len(), 24);
    for frame in units.as_chunks::<2>().0 {
        assert_eq!(frame[0], *base.next().unwrap());
        assert_eq!(frame[1][0] >> 1, 62);
        assert_ne!(frame[1], *rpu.next().unwrap());
    }
    let report = serve(&["probe-source"], &[init, frag].concat());
    assert!(
        String::from_utf8(report)
            .unwrap()
            .contains(r#""dolby_vision":{"profile":8,"level":1,"compatibility":1}"#)
    );
}

#[test]
fn conversion_refuses_other_profiles_and_incomplete_enhancement_layers() {
    for name in [
        "hevc-hdr.mp4",
        "dolby-vision-81.mp4",
        "dolby-vision-7-fel.mkv",
        "dolby-vision-7-mel.mp4",
    ] {
        let file = fixture(name);
        assert!(exchange(&["init-source", "0", "none", "--dolby-vision-81"], &file).is_err());
        assert!(
            exchange(
                &[
                    "fragment-source",
                    "0",
                    "none",
                    "0",
                    "1",
                    "1",
                    "--dolby-vision-81"
                ],
                &file
            )
            .is_err()
        );
    }
}
