use super::*;

fn atom(kind: &[u8; 4], body: usize) -> Vec<u8> {
    let mut atom = u32::try_from(body + 8).unwrap().to_be_bytes().to_vec();
    atom.extend_from_slice(kind);
    atom.resize(body + 8, 0);
    atom
}

fn over(file: &[u8]) -> Result<bool, Error> {
    atoms(file, file.len() as u64, &Limits::default())
}

#[test]
fn atoms_that_reach_the_files_end_are_whole() {
    let mut file = [atom(b"ftyp", 16), atom(b"mdat", 300), atom(b"moof", 40)].concat();
    assert_eq!(over(&file), Ok(false));
    for cut in [1, 30, 47, 100] {
        assert_eq!(over(&file[..file.len() - cut]), Ok(true), "{cut}");
    }
    // One to the file's end, and one whose length takes eight bytes.
    file.extend([&[0, 0, 0, 0], b"mdat".as_slice(), &[1; 50]].concat());
    assert_eq!(over(&file), Ok(false));
    let long = [
        &1u32.to_be_bytes(),
        b"mdat".as_slice(),
        &500u64.to_be_bytes(),
    ]
    .concat();
    assert_eq!(over(&long), Ok(true));
}

#[test]
fn a_hole_where_an_atom_should_start_breaks_the_chain() {
    let parts = [atom(b"ftyp", 16), atom(b"moof", 40), atom(b"mdat", 300)];
    let mut file = parts.concat();
    file[24..40].fill(0);
    assert!(over(&file).is_err());
    let short = [parts[0].clone(), vec![0, 0, 0, 7], b"free".to_vec()].concat();
    assert!(over(&short).is_err());
}
