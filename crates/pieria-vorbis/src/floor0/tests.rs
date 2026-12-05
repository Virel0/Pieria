use super::*;
use crate::testing::{Writer, packed_float};

/// A book of 4 entries of 2 dimensions, lattice values 0.25 and 0.5.
fn books() -> Vec<Codebook> {
    let mut w = Writer::default();
    w.codebook(2, &[2, 2, 2, 2]).put(4, 1);
    w.put(32, packed_float(1, -2))
        .put(32, packed_float(1, -2))
        .put(4, 0)
        .put(1, 0);
    w.put(1, 0).put(1, 1);
    vec![Codebook::read(&mut Bits::new(&w.bytes), &pieria_core::Limits::default()).unwrap()]
}

/// Order 4 at 44.1 kHz, a Bark map of 64, amplitudes of 6 bits offset by 100, book 0.
fn floor(books: &[Codebook]) -> Floor0 {
    let mut w = Writer::default();
    w.put(8, 4)
        .put(16, 44_100)
        .put(16, 64)
        .put(6, 6)
        .put(8, 100)
        .put(4, 0)
        .put(8, 0);
    Floor0::read(&mut Bits::new(&w.bytes), books).unwrap()
}

#[test]
fn decodes_coefficients_adding_each_vectors_last_value() {
    let books = books();
    let f = floor(&books);
    // Amplitude 40, book 0 (ilog(1) = 1 bit), entries 1 (0.5, 0.25) and 2 (0.25, 0.5).
    let mut w = Writer::default();
    w.put(6, 40).put(1, 0).code(2, 0b01).code(2, 0b10);
    let mut c = Vec::new();
    assert_eq!(
        f.decode(&mut Bits::new(&w.bytes), &books, &mut c).unwrap(),
        Decoded::Used
    );
    // The second vector adds the first's last value, 0.25.
    assert_eq!(c, [40.0, 0.5, 0.25, 0.5, 0.75]);
    // Amplitude 0 is unused; a packet ending early is unused too (Vorbis I, 6.2.2).
    assert_eq!(
        f.decode(&mut Bits::new(&[0]), &books, &mut c).unwrap(),
        Decoded::Unused
    );
    let mut w = Writer::default();
    w.put(6, 40).put(1, 0).code(2, 0b01);
    let short = &w.bytes[..1];
    assert_eq!(
        f.decode(&mut Bits::new(short), &books, &mut c).unwrap(),
        Decoded::Unused
    );
}

#[test]
fn draws_the_filter_response() {
    let books = books();
    let f = floor(&books);
    let coefficients = [1.0, 0.5, 0.25, 0.5, 0.75];
    let mut spectrum = vec![1.0f32; 256];
    f.apply(&coefficients, &mut spectrum);
    // Bin 0 maps to Bark 0, ω = 0: even order, p = 0 and q = Π 4 (cos c − 1)² over the even
    // coefficients.
    let q: f64 = [0.5f64, 0.5]
        .iter()
        .map(|c| 4.0 * (c.cos() - 1.0).powi(2))
        .product();
    let want = (0.115_129_25 * (100.0 / 63.0 / q.sqrt() - 100.0)).exp();
    assert!(
        (f64::from(spectrum[0]) - want).abs() < want * 1e-5,
        "{} {want}",
        spectrum[0]
    );
    assert!(spectrum.iter().all(|v| v.is_finite() && *v > 0.0));
    // Neighbouring bins on one Bark step share a value: the top ones, where the steps are wide.
    assert_eq!(spectrum[254], spectrum[255]);
    assert_ne!(spectrum[0], spectrum[1]);
}
