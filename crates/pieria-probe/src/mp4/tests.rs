use super::*;
use crate::report::Colour;

#[test]
fn reads_colr_nclc_and_nclx_codes() {
    let nclc = [b"nclc".as_slice(), &[0, 9, 0, 16, 0, 9]].concat();
    assert_eq!(
        colr(&nclc),
        Some(Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: None
        })
    );
    // nclx's range byte isn't read.
    let nclx = [b"nclx".as_slice(), &[0, 1, 0, 1, 0, 1, 0x80]].concat();
    assert_eq!(
        colr(&nclx).map(|c| (c.transfer, c.full_range)),
        Some((1, None))
    );
    // A code too large for H.273 reads as unspecified.
    let big = [b"nclc".as_slice(), &[1, 0, 0, 1, 0, 1]].concat();
    assert_eq!(colr(&big).map(|c| c.primaries), Some(2));
    // Other forms, such as an ICC profile, and short atoms give nothing.
    assert_eq!(colr(b"prof\0\0\0\0\0\0"), None);
    assert_eq!(colr(b"nclc\0\x01"), None);
}

#[test]
fn reads_pasp_and_fiel() {
    assert_eq!(pasp(&[0, 0, 0, 40, 0, 0, 0, 33]), Some((40, 33)));
    assert_eq!(pasp(&[0, 0, 0, 4, 0, 0, 0, 2]), Some((2, 1)));
    assert_eq!(pasp(&[0, 0, 0, 0, 0, 0, 0, 1]), None);
    assert_eq!(pasp(&[0, 0, 0, 1]), None);
    assert_eq!(fiel(&[1, 0]), Some(false));
    assert_eq!(fiel(&[2, 9]), Some(true));
    assert_eq!(fiel(&[3, 0]), None);
    assert_eq!(fiel(&[]), None);
}

#[test]
fn names_codecs_by_format_and_object_type() {
    assert_eq!(Codec::from_mp4(*b"hev1", None), Codec::Hevc);
    assert_eq!(Codec::from_mp4(*b"dvh1", None), Codec::Hevc);
    assert_eq!(Codec::from_mp4(*b"dav1", None), Codec::Av1);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x40)), Codec::Aac);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x67)), Codec::Aac);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0xA9)), Codec::Dts);
    assert_eq!(Codec::from_mp4(*b"dtsl", None), Codec::Dts);
    assert_eq!(Codec::from_mp4(*b"dtsx", None), Codec::DtsUhd);
    assert_eq!(Codec::from_mp4(*b"mlpa", None), Codec::TrueHd);
    assert_eq!(Codec::from_mp4(*b"sowt", None), Codec::Pcm);
    assert_eq!(Codec::from_mp4(*b"tx3g", None), Codec::MovText);
    // MPEG-1 and MPEG-2 audio objects can be any layer, which the object type doesn't say.
    assert_eq!(
        Codec::from_mp4(*b"mp4a", Some(0x6B)),
        Codec::Other("mp4a.6B".into())
    );
    assert_eq!(Codec::from_mp4(*b"mp4a", None), Codec::Other("mp4a".into()));
    assert_eq!(Codec::from_mp4(*b"ac-4", None), Codec::Other("ac-4".into()));
}

#[test]
fn tells_mp4_files_by_their_first_atom() {
    let limits = Limits::default();
    for kind in [b"moov", b"mdat", b"free", b"wide", b"skip", b"pnot"] {
        let head = [[0, 0, 0, 8].as_slice(), kind].concat();
        // Recognised, then refused for having no movie.
        assert!(
            !matches!(
                crate::probe(&head[..], &limits),
                Err(Error::Unsupported { what, .. }) if what.contains("doesn't describe")
            ),
            "{kind:?}"
        );
    }
    assert!(matches!(
        crate::probe(&b"\0\0\0\x08abcd"[..], &limits),
        Err(Error::Unsupported { what, .. }) if what.contains("doesn't describe")
    ));
}
