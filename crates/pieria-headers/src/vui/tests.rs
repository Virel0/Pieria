use super::*;

#[test]
fn reads_the_sample_aspect_ratio_table() {
    let mut r = BitReader::new(&[14]);
    assert_eq!(aspect_ratio(&mut r).unwrap(), Some((4, 3)));
    let mut r = BitReader::new(&[255, 0, 64, 0, 45]);
    assert_eq!(aspect_ratio(&mut r).unwrap(), Some((64, 45)));
    let mut r = BitReader::new(&[0]);
    assert_eq!(aspect_ratio(&mut r).unwrap(), None, "unspecified");
    let mut r = BitReader::new(&[200]);
    assert_eq!(aspect_ratio(&mut r).unwrap(), None, "reserved");
}
