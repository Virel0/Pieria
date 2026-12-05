use super::*;
use crate::testing::BitWriter;

/// Decodes `w`'s bits as one subframe of `n` samples of `bits` bits.
fn decode(w: &BitWriter, n: usize, bits: u32) -> Result<Vec<i64>, Error> {
    let data = w.bytes();
    let mut out = vec![0; n];
    decode_subframe(&mut Bits::new(&data), &mut out, bits)?;
    Ok(out)
}

/// A test signal in `bits` bits: a triangle wave of a sixteenth of full scale with a wobble,
/// smooth enough that every predictor's residual stays far below 2^31.
fn signal(n: usize, bits: u32) -> Vec<i64> {
    let peak = (1i64 << (bits - 1)) - 1;
    (0..n as i64)
        .map(|i| ((i * 2 % 64 - 32).abs() - 16) * peak / 256 + i * i % 7)
        .collect()
}

/// What a fixed predictor of `order` predicts for sample `i` of `s`.
fn fixed_prediction(s: &[i64], i: usize, order: usize) -> i64 {
    match order {
        0 => 0,
        1 => s[i - 1],
        2 => 2 * s[i - 1] - s[i - 2],
        3 => 3 * s[i - 1] - 3 * s[i - 2] + s[i - 3],
        _ => 4 * s[i - 1] - 6 * s[i - 2] + 4 * s[i - 3] - s[i - 4],
    }
}

/// How a test writes a residual: partition order, each partition's Rice parameter (or, as an
/// error, the bits per residual of an escaped partition), and whether parameters take 5 bits.
struct Coding {
    partition_order: u32,
    parameters: Vec<Result<u32, u32>>,
    rice2: bool,
}

impl Coding {
    /// One partition of parameter `k`, in 5 bits if 4 can't hold it.
    fn rice(k: u32) -> Self {
        Self {
            partition_order: 0,
            parameters: vec![Ok(k)],
            rice2: k > 14,
        }
    }

    /// Writes `residual`, the residual of a predictor of `order` over a block of
    /// `residual.len() + order` samples.
    fn write(&self, w: &mut BitWriter, residual: &[i64], order: usize) {
        w.put(u64::from(self.rice2), 2)
            .put(u64::from(self.partition_order), 4);
        let per = (residual.len() + order) >> self.partition_order;
        let (escape, bits) = if self.rice2 { (31, 5) } else { (15, 4) };
        let mut rest = residual;
        for (i, parameter) in self.parameters.iter().enumerate() {
            let count = if i == 0 { per - order } else { per };
            let (part, after) = rest.split_at(count);
            match *parameter {
                Ok(k) => {
                    w.put(u64::from(k), bits);
                    for &v in part {
                        w.rice(v, k);
                    }
                }
                Err(width) => {
                    w.put(escape, bits).put(u64::from(width), 5);
                    for &v in part {
                        w.signed(v, width);
                    }
                }
            }
            rest = after;
        }
        assert!(rest.is_empty());
    }
}

/// A fixed predictor subframe of `s`, of `bits` bits.
fn fixed_subframe(s: &[i64], order: usize, bits: u32, coding: &Coding) -> BitWriter {
    let mut w = BitWriter::new();
    w.put(0, 1).put(8 + order as u64, 6).put(0, 1);
    for &v in &s[..order] {
        w.signed(v, bits);
    }
    let residual: Vec<i64> = (order..s.len())
        .map(|i| s[i] - fixed_prediction(s, i, order))
        .collect();
    coding.write(&mut w, &residual, order);
    w
}

/// A linear predictor subframe of `s` with `coefficients` (newest sample first) of `precision`
/// bits and `shift`.
fn lpc_subframe(
    s: &[i64],
    coefficients: &[i64],
    precision: u32,
    shift: u32,
    bits: u32,
    coding: &Coding,
) -> BitWriter {
    let order = coefficients.len();
    let mut w = BitWriter::new();
    w.put(0, 1).put(31 + order as u64, 6).put(0, 1);
    for &v in &s[..order] {
        w.signed(v, bits);
    }
    w.put(u64::from(precision - 1), 4)
        .signed(i64::from(shift), 5);
    for &c in coefficients {
        w.signed(c, precision);
    }
    let residual: Vec<i64> = (order..s.len())
        .map(|i| {
            let p: i64 = (0..order).map(|j| coefficients[j] * s[i - 1 - j]).sum();
            s[i] - (p >> shift)
        })
        .collect();
    coding.write(&mut w, &residual, order);
    w
}

#[test]
fn constant_and_verbatim_subframes() {
    let mut w = BitWriter::new();
    w.put(0, 1).put(0, 6).put(0, 1).signed(-5, 8);
    assert_eq!(decode(&w, 3, 8).unwrap(), [-5, -5, -5]);
    let mut w = BitWriter::new();
    w.put(0, 1).put(1, 6).put(0, 1);
    for v in [-128, 127, 0, 3] {
        w.signed(v, 8);
    }
    assert_eq!(decode(&w, 4, 8).unwrap(), [-128, 127, 0, 3]);
}

#[test]
fn wasted_bits_are_shifted_back_in() {
    // 3 wasted bits of 16: samples stored in 13 bits, as RFC 9639, 9.2.2's example.
    let mut w = BitWriter::new();
    w.put(0, 1).put(1, 6).put(1, 1).unary(2);
    for v in [-4096, 4095, 1] {
        w.signed(v, 13);
    }
    assert_eq!(decode(&w, 3, 16).unwrap(), [-32768, 32760, 8]);
}

#[test]
fn every_fixed_predictor_order() {
    for bits in [8, 16, 24, 33] {
        let s = signal(64, bits);
        for order in 0..=4 {
            let w = fixed_subframe(&s, order, bits, &Coding::rice(bits - 4));
            assert_eq!(
                decode(&w, s.len(), bits).unwrap(),
                s,
                "order {order}, {bits}"
            );
        }
    }
}

#[test]
fn linear_predictors_of_orders_1_to_32() {
    for bits in [12, 24, 33] {
        let s = signal(96, bits);
        for order in 1..=32 {
            // Coefficients summing to about one, so the residual stays small.
            let coefficients: Vec<i64> = (0..order)
                .map(|j| if j == 0 { 1 << 13 } else { (j as i64 % 5) - 2 })
                .collect();
            let w = lpc_subframe(&s, &coefficients, 15, 13, bits, &Coding::rice(bits - 3));
            assert_eq!(
                decode(&w, s.len(), bits).unwrap(),
                s,
                "order {order}, {bits} bits"
            );
        }
    }
}

#[test]
fn partitions_rice2_and_escaped_partitions() {
    let s = signal(64, 24);
    let coding = Coding {
        partition_order: 2,
        parameters: vec![Ok(21), Err(25), Err(0), Ok(30)],
        rice2: true,
    };
    // The third partition holds zeros only, escaped with no bits each.
    let mut s = s;
    let third = 2 * 16..3 * 16;
    for i in third.clone() {
        s[i] = s[i - 1];
    }
    let w = fixed_subframe(&s, 1, 24, &coding);
    assert_eq!(decode(&w, 64, 24).unwrap(), s);
    // An escape in a 4-bit coded residual is 0b1111.
    let coding = Coding {
        partition_order: 1,
        parameters: vec![Err(26), Ok(14)],
        rice2: false,
    };
    let w = fixed_subframe(&s, 2, 24, &coding);
    assert_eq!(decode(&w, 64, 24).unwrap(), s);
}

#[test]
fn an_empty_first_partition_as_ffmpeg_writes_it() {
    // Partitions as long as the predictor order leave the first empty: RFC 9639, 9.2.7 forbids
    // it, but ffmpeg's encoder writes it and both reference decoders take it.
    let s = signal(64, 16);
    let coding = Coding {
        partition_order: 4,
        parameters: vec![Ok(9); 16],
        rice2: false,
    };
    let w = fixed_subframe(&s, 4, 16, &coding);
    assert_eq!(decode(&w, 64, 16).unwrap(), s);
    // A block no longer than the order, all warm-up: its one partition's parameter is still
    // there, and read, before the next subframe.
    let s = signal(4, 16);
    let mut w = fixed_subframe(&s, 4, 16, &Coding::rice(0));
    w.align().put(0x5A, 8);
    let data = w.bytes();
    let mut r = Bits::new(&data);
    let mut out = [0; 4];
    decode_subframe(&mut r, &mut out, 16).unwrap();
    assert_eq!(out[..], s);
    r.align();
    assert_eq!(r.read(8).unwrap(), 0x5A);
}

/// Decoding `w` fails with an [`Error::Invalid`] or [`Error::Unsupported`] saying `what`.
fn fails(w: &BitWriter, n: usize, bits: u32, what: &str) {
    match decode(w, n, bits) {
        Err(Error::Invalid { what: got, .. } | Error::Unsupported { what: got, .. }) => {
            assert_eq!(got, what);
        }
        other => panic!("{what}: {other:?}"),
    }
}

#[test]
fn headers_the_specification_forbids_or_reserves() {
    let mut w = BitWriter::new();
    w.put(1, 1).put(0, 7);
    fails(
        &w,
        1,
        8,
        "a subframe header that doesn't start with a zero bit",
    );
    for kind in [2, 7, 13, 31] {
        let mut w = BitWriter::new();
        w.put(0, 1).put(kind, 6).put(0, 1).put(0, 16);
        fails(&w, 1, 8, "a reserved subframe type");
    }
    // 8 wasted bits of 8 leave none.
    let mut w = BitWriter::new();
    w.put(0, 1).put(1, 6).put(1, 1).unary(7).put(0, 8);
    fails(&w, 1, 8, "wasted bits that leave no bits per sample");
}

#[test]
fn predictors_the_specification_forbids() {
    let s = signal(16, 16);
    let mut w = lpc_subframe(&s, &[1], 15, 0, 16, &Coding::rice(4));
    let mut bytes = w.bytes();
    // The precision follows the header byte and one 16-bit warm-up sample.
    bytes[3] |= 0xF0;
    w = BitWriter::new();
    for b in bytes {
        w.put(u64::from(b), 8);
    }
    fails(&w, 16, 16, "the forbidden coefficient precision");
    let mut w = BitWriter::new();
    w.put(0, 1).put(32, 6).put(0, 1).signed(0, 16);
    w.put(14, 4).signed(-1, 5).signed(1, 15);
    fails(&w, 16, 16, "a negative prediction shift");
    let w = fixed_subframe(&signal(4, 8), 4, 8, &Coding::rice(2));
    fails(&w, 3, 8, "a predictor order larger than the block");
}

#[test]
fn residuals_the_specification_forbids_or_reserves() {
    let mut w = BitWriter::new();
    w.put(0, 1).put(8, 6).put(0, 1).put(2, 2);
    fails(&w, 4, 8, "a reserved residual coding method");
    let mut w = BitWriter::new();
    w.put(0, 1).put(8, 6).put(0, 1).put(0, 2).put(1, 4);
    fails(&w, 5, 8, "partitions that don't divide the block");
    let mut w = BitWriter::new();
    w.put(0, 1).put(10, 6).put(0, 1).signed(0, 8).signed(0, 8);
    w.put(0, 2).put(2, 4);
    fails(&w, 4, 8, "a first partition shorter than the warm-up");
    // A folded residual of 2^32 with parameter 0: 2^32 zeros would be needed; with parameter
    // 30, a quotient of 4 is already too large.
    let mut w = BitWriter::new();
    w.put(0, 1)
        .put(8, 6)
        .put(0, 1)
        .put(1, 2)
        .put(0, 4)
        .put(30, 5);
    w.unary(4).put(0, 30);
    fails(&w, 1, 32, "a residual too large");
}

#[test]
fn a_prediction_outside_the_bit_depth_is_refused() {
    // 8 bits: 100 then a residual of 100 with a first order predictor gives 200.
    let mut w = BitWriter::new();
    w.put(0, 1).put(9, 6).put(0, 1).signed(100, 8);
    w.put(0, 2).put(0, 4).put(7, 4).rice(100, 7);
    fails(
        &w,
        2,
        8,
        "a predicted sample outside its subframe's bit depth",
    );
}

#[test]
fn running_out_of_data_is_truncated() {
    let s = signal(64, 16);
    let w = fixed_subframe(&s, 2, 16, &Coding::rice(12));
    let data = w.bytes();
    for len in 0..data.len() {
        let mut out = vec![0; 64];
        let result = decode_subframe(&mut Bits::new(&data[..len]), &mut out, 16);
        assert!(matches!(result, Err(Error::Truncated { .. })), "{len}");
    }
}

#[test]
fn the_largest_residuals_of_long_rice_parameters_fit_32_bits_folded() {
    // A fixed predictor of order 0 at 32 bits, so that samples are the residuals: `pad` zeros
    // with parameter k, then one code of quotient q and k low bits all ones, placed across the
    // reader's refills.
    let subframe = |k: u32, pad: usize, q: u64| {
        let mut w = BitWriter::new();
        w.put(0, 1)
            .put(8, 6)
            .put(0, 1)
            .put(1, 2)
            .put(0, 4)
            .put(u64::from(k), 5);
        for _ in 0..pad {
            w.unary(0).put(0, k);
        }
        w.unary(q).put((1 << k) - 1, k);
        w
    };
    let unfold = |folded: u64| (folded >> 1) as i64 ^ -((folded & 1) as i64);
    for pad in 0..16 {
        // With k = 26, every code the reader can hold whole stays below 2^32 folded; with
        // more, the largest quotient below it must be checked.
        let last = |w: &BitWriter| decode(w, pad + 1, 32).map(|s| s[pad]);
        assert_eq!(last(&subframe(26, pad, 36)), Ok(unfold((37 << 26) - 1)));
        for k in 27..=30 {
            let q = u64::from(u32::MAX) >> k;
            let folded = (q << k) | ((1 << k) - 1);
            assert_eq!(last(&subframe(k, pad, q)), Ok(unfold(folded)), "k {k}");
            fails(
                &subframe(k, pad, q + 1),
                pad + 1,
                32,
                "a residual too large",
            );
        }
    }
}
