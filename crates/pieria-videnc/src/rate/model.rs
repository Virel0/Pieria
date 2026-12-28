//! What the rate control's model of a picture's bits starts from, by role.

use crate::rate::{MAX_QP, Quantiser, Role};

/// How much finer the quantiser of key pictures is than P pictures', as every picture until the
/// next one is predicted from them, and how much coarser that of B pictures: of those others are
/// predicted from, and the rest. Set by BD-rate over the benchmark's clips.
pub(super) const OFFSETS: [f64; 4] = [-4.0, 0.0, 3.0, 5.0];

/// By role, the factor of a picture's bits to its cost at the quantiser 30 to begin with,
/// and the binary logarithm of its bits at each sixth quantiser from 18 to 48 over those at that
/// one: both the middle of what was measured on the benchmark's clips.
pub(super) const FACTORS: [f64; 4] = [3.1, 5.0, 3.2, 3.0];
pub(super) const FALLS: [[f64; 6]; 4] = [
    [1.35, 0.65, 0.0, -0.56, -1.27, -2.0],
    [1.5, 0.7, 0.0, -1.2, -2.9, -3.9],
    [1.7, 1.0, 0.0, -1.9, -4.0, -5.5],
    [1.9, 1.1, 0.0, -1.95, -4.2, -5.8],
];

/// A role's place in the tables.
pub(super) fn place(role: Role) -> usize {
    match role {
        Role::Key => 0,
        Role::P => 1,
        Role::B { reference: true } => 2,
        Role::B { reference: false } => 3,
    }
}

pub(super) fn of(table: &[f64; 4], role: Role) -> f64 {
    table.get(place(role)).copied().unwrap_or(1.0)
}

/// How many times the bits it takes at the quantiser 30 a picture of `role` takes at `qp`, straight
/// lines between the logarithms of [`FALLS`] and past them.
pub(super) fn times(role: Role, qp: f64) -> f64 {
    let falls = FALLS.get(place(role)).copied().unwrap_or_default();
    let at = (qp - 18.0) / 6.0;
    let from = at.clamp(0.0, 4.0).floor();
    let two = falls
        .get(from as usize..)
        .and_then(|f| f.first_chunk::<2>());
    let [a, b] = two.copied().unwrap_or_default();
    power(a + (b - a) * (at - from))
}

/// 2 to the power `x`, near enough, `x` being held to −1000 to 1000.
pub(super) fn power(x: f64) -> f64 {
    let x = x.clamp(-1000.0, 1000.0);
    let whole = x.floor();
    let y = (x - whole) * std::f64::consts::LN_2;
    // The exponential's series, which seven terms end to one part in a million below 1.
    let series = (1..8)
        .rev()
        .fold(1.0, |sum, n| 1.0 + sum * y / f64::from(n));
    // The power of two whose exponent this is.
    series * f64::from_bits(((whole as i64 + 1023) as u64) << 52)
}

/// About the mean square of what a picture loses at the quantiser `qp`: a twelfth of the square of
/// its step, which is 0.625 at 0 and doubles every six.
pub fn distortion(qp: f64) -> f32 {
    (0.625 * 0.625 / 12.0 * power(qp / 3.0)) as f32
}

/// The quantiser `qp`, whole steps of it, of a picture that isn't held to any bits.
pub(super) fn free(qp: f64) -> Quantiser {
    Quantiser {
        qp: qp.clamp(0.0, f64::from(MAX_QP)) as u8,
        most: u64::MAX,
        expected: 0,
    }
}
