use super::*;
use crate::testing::{pat, pmt};

#[test]
fn reads_programs_and_leaves_out_the_network_entry() {
    let section = pat(&[(0, 0x10), (1, 0x1000), (2, 0x1001)]);
    assert_eq!(programs(&section, 0).unwrap(), [(1, 0x1000), (2, 0x1001)]);
}

#[test]
fn reads_a_program_map_with_language_and_registration() {
    let lang_desc = vec![10, 4, b'F', b'R', b'A', 0];
    let reg_desc = vec![5, 4, b'A', b'C', b'-', b'3'];
    let section = pmt(
        1,
        0x100,
        &[
            (0x1B, 0x100, vec![]),
            (0x06, 0x101, [lang_desc, reg_desc].concat()),
        ],
    );
    let (pcr, streams) = program_map(&section, 0).unwrap();
    assert_eq!(pcr, 0x100);
    assert_eq!((streams[0].stream_type, streams[0].pid), (0x1B, 0x100));
    let audio = &streams[1];
    assert_eq!(language(&audio.descriptors).as_deref(), Some("fra"));
    assert_eq!(registration(&audio.descriptors), Some(*b"AC-3"));
}

#[test]
fn refuses_a_table_with_a_bad_crc_or_the_wrong_id() {
    let mut section = pat(&[(1, 0x1000)]);
    let last = section.len() - 1;
    section[last] ^= 1;
    assert!(matches!(programs(&section, 0), Err(Error::Invalid { .. })));
    assert!(
        program_map(&pat(&[(1, 0x1000)]), 0).is_err(),
        "a PAT isn't a PMT"
    );
}

#[test]
fn puts_a_section_back_together_across_packets() {
    let section = pmt(1, 0x100, &[(0x1B, 0x100, vec![0x55; 200])]);
    let mut assembler = Assembler::default();
    let (first, rest) = section.split_at(100);
    assert_eq!(assembler.push(&[&[0][..], first].concat(), true), None);
    assert_eq!(assembler.push(rest, false), Some(section.clone()));
    // A pointer field skips the end of a previous section.
    let mut fresh = Assembler::default();
    assert_eq!(
        fresh.push(&[&[2, 0xAA, 0xBB][..], &section].concat(), true),
        Some(section)
    );
    assert_eq!(
        Assembler::default().push(&[9, 1], false),
        None,
        "nothing before a start"
    );
}
