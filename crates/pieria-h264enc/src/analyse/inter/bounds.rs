//! What says that a search or smaller partitions aren't worth their time.

use crate::blocks::part;
use crate::pixels::satd;

/// The cost up to which direct prediction is taken without a search, by what it costs `beside`,
/// left and above, where searches found nothing better: a quarter more than their mean. What is left
/// there is mostly noise that no vector predicts better. At most every other macroblock goes
/// without a search so, or a wrong vector would be handed on through the whole picture.
pub(super) fn usual(beside: [Option<u32>; 2]) -> u32 {
    let [Some(a), Some(b)] = beside else {
        return 0;
    };
    let mean = (a + b) / 2;
    mean + mean / 4
}

/// Whether one quarter's transformed differences are more than an eighth above another's. Where
/// they aren't, no part of the macroblock moves by itself.
pub(super) fn uneven(source: &[[u8; 16]; 16], predicted: &[[u8; 16]; 16]) -> bool {
    let quarters = [(0, 0), (8, 0), (0, 8), (8, 8)].map(|at| {
        let (a, b): ([[u8; 8]; 8], _) = (part(source, at), part(predicted, at));
        satd(&a, &b)
    });
    let least = quarters.iter().fold(u32::MAX, |least, &q| least.min(q));
    quarters.iter().any(|&q| q > least + least / 8)
}
