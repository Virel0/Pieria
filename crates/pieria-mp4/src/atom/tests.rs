use super::*;
use crate::testing::atom;

#[test]
fn reads_32_bit_64_bit_and_to_the_end_sizes() {
    let plain = atom(b"free", &[0; 4]);
    assert_eq!(
        read_header(plain.as_slice(), 0).unwrap(),
        Header {
            kind: *b"free",
            data_at: 8,
            end: Some(12)
        }
    );
    let mut wide = 1u32.to_be_bytes().to_vec();
    wide.extend_from_slice(b"mdat");
    wide.extend_from_slice(&20u64.to_be_bytes());
    wide.extend_from_slice(&[0; 4]);
    assert_eq!(
        read_header(wide.as_slice(), 0).unwrap(),
        Header {
            kind: *b"mdat",
            data_at: 16,
            end: Some(20)
        }
    );
    let open = [0, 0, 0, 0, b'm', b'd', b'a', b't', 1, 2, 3];
    let header = read_header(open.as_slice(), 0).unwrap();
    assert_eq!(header.end, None);
    assert_eq!(
        read_body(open.as_slice(), &header, &Limits::default()).unwrap(),
        [1, 2, 3]
    );
}

#[test]
fn refuses_impossible_sizes() {
    let small = [0, 0, 0, 4, b'f', b'r', b'e', b'e'];
    assert!(matches!(
        read_header(small.as_slice(), 0),
        Err(Error::Invalid { .. })
    ));
    // At byte 8, a size of 2^64 - 1 runs past any possible file.
    let mut huge = vec![0; 8];
    huge.extend_from_slice(&1u32.to_be_bytes());
    huge.extend_from_slice(b"mdat");
    huge.extend_from_slice(&u64::MAX.to_be_bytes());
    assert!(matches!(
        read_header(huge.as_slice(), 8),
        Err(Error::Invalid { .. })
    ));
    let past = atom(b"moov", &[0; 100]);
    let header = read_header(past.as_slice(), 0).unwrap();
    assert_eq!(
        read_body(&past[..50], &header, &Limits::default()),
        Err(Error::Truncated { at: 50 })
    );
}

#[test]
fn walks_child_atoms_and_stops_at_a_bad_one() {
    let data = [atom(b"mvhd", &[1, 2]), atom(b"trak", &[3])].concat();
    let found: Vec<([u8; 4], Vec<u8>, u64)> = children(&data, 100)
        .map(|c| c.map(|c| (c.kind, c.body.to_vec(), c.at)))
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        found,
        vec![(*b"mvhd", vec![1, 2], 108), (*b"trak", vec![3], 118)]
    );
    let to_end = [0, 0, 0, 0, b'f', b'r', b'e', b'e'];
    let mut walk = children(&to_end, 0);
    assert!(matches!(walk.next(), Some(Err(Error::Invalid { .. }))));
    assert!(walk.next().is_none());
    let running_over = [0, 0, 0, 20, b'f', b'r', b'e', b'e', 0];
    assert!(matches!(
        children(&running_over, 0).next(),
        Some(Err(Error::Invalid { .. }))
    ));
}

#[test]
fn a_short_field_names_where_the_data_ended() {
    let mut r = Reader::new(&[0, 1, 2], 40);
    assert_eq!(r.u16().unwrap(), 1);
    assert_eq!(r.u32(), Err(Error::Truncated { at: 43 }));
    assert_eq!(r.skip(2), Err(Error::Truncated { at: 43 }));
}

#[test]
fn top_level_atoms_are_given_up_to_what_is_none() {
    let data = [
        atom(b"ftyp", &[1; 8]),
        atom(b"oddx", &[2]),
        vec![0, 0, 0, 3],
    ]
    .concat();
    let mut found = Vec::new();
    let all = Limits::default();
    let stop = each_atom(&data[..], &all, |a| {
        found.push((a.kind.bytes(), a.at, a.end));
        Ok(())
    });
    assert_eq!(stop, Ok(25), "before the bytes that are no atom");
    assert_eq!(found, [(*b"ftyp", 0, 16), (*b"oddx", 16, 25)]);
    // One that runs past the file's end is given as it says.
    let past = each_atom(&data[..20], &all, |a| {
        assert!(a.data_at <= 24);
        Ok(())
    });
    assert_eq!(past, Ok(16), "its header is cut");
    assert_eq!(each_atom(&data[..24], &all, |_| Ok(())), Ok(25));
    let tight = Limits {
        max_elements: 1,
        ..all
    };
    assert!(each_atom(&data[..], &tight, |_| Ok(())).is_err());
}
