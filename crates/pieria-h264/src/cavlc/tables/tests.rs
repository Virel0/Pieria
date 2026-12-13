use super::*;
use crate::cavlc::runs::{RUN_BEFORE, TOTAL_ZEROS, TOTAL_ZEROS_CHROMA_DC};

/// Kraft's sum of a table's codes: the share of 16-bit patterns that start with a code.
fn kraft(lut: &Lut) -> f64 {
    let hits = (0u32..1 << 16)
        .filter(|&p| {
            let data = (p << 16).to_be_bytes();
            let mut b = crate::bits::Bits::new(&data, 0);
            crate::cavlc::lookup(&mut b, lut).is_ok()
        })
        .count();
    hits as f64 / 65536.0
}

#[test]
fn coeff_token_tables_are_prefix_codes() {
    // Each leaves exactly one code unused: 15 zeros, 13 zeros, 10 zeros; the chroma DC table
    // none.
    let unused = [2f64.powi(-15), 2f64.powi(-13), 2f64.powi(-10), 0.0];
    for (lut, unused) in COEFF_TOKEN.iter().zip(unused) {
        let sum = kraft(lut);
        assert!((sum + unused - 1.0).abs() < 1e-12, "{sum}");
    }
}

#[test]
fn coeff_token_tables_hold_every_token() {
    for (table, lut) in COEFF_TOKEN.iter().enumerate() {
        let most = if table == 3 { 4 } else { 16 };
        let mut seen = std::collections::BTreeSet::new();
        for e in lut.iter().flatten().filter(|e| e.len > 0) {
            seen.insert((e.a, e.b));
        }
        let all: usize = (0..=most).map(|tc: usize| tc.min(3) + 1).sum();
        assert_eq!(seen.len(), all, "table {table}");
    }
}

#[test]
fn zero_and_run_tables_are_complete() {
    for (i, lut) in TOTAL_ZEROS.iter().enumerate() {
        let sum = kraft(lut);
        // tzVlcIndex 1 leaves the nine-zero code unused.
        let unused = if i == 0 { 2f64.powi(-9) } else { 0.0 };
        assert!(
            (sum + unused - 1.0).abs() < 1e-12,
            "total_zeros {}: {sum}",
            i + 1
        );
    }
    for lut in TOTAL_ZEROS_CHROMA_DC.iter() {
        assert!((kraft(lut) - 1.0).abs() < 1e-12);
    }
    for (i, lut) in RUN_BEFORE.iter().enumerate() {
        let unused = if i == 6 { 2f64.powi(-11) } else { 0.0 };
        assert!(
            (kraft(lut) + unused - 1.0).abs() < 1e-12,
            "run_before {}",
            i + 1
        );
    }
}
