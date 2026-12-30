use super::*;
use crate::number::{Mixed, Narrow, Wide};

/// Numbers all over 16 bits, the same each time.
fn noise(n: usize, seed: u32) -> Vec<i16> {
    let mut x = seed;
    std::iter::repeat_with(|| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (x >> 16) as i16
    })
    .take(n)
    .collect()
}

#[test]
fn sums_wrap_and_weights_move_as_one_at_a_time() {
    for order in [16, 32, 64, 256, 1280] {
        let (inputs, moves) = (noise(order, 1), noise(order, 2));
        for direction in [-1, 0, 1] {
            let start = noise(order, 3);
            let mut weights = start.clone();
            let sum = narrow(&mut weights, &inputs, &moves, direction);
            let products = start.iter().zip(&inputs);
            let expected: i64 = products.map(|(&w, &i)| i64::from(w) * i64::from(i)).sum();
            assert_eq!(sum, expected as i32);
            for ((&now, &was), &by) in weights.iter().zip(&start).zip(&moves) {
                let direction = direction as i16;
                assert_eq!(now, was.wrapping_add(by.wrapping_mul(direction)));
            }
        }
    }
    // Sixteen products of −32768 × −32768 come to 2^34, which 32 bits wrap to zero.
    let low = [i16::MIN; 16];
    assert_eq!(narrow(&mut low.clone(), &low, &low, 0), 0);
}

#[test]
fn a_reset_filter_gives_what_a_new_one_does() {
    fn check<W: Widths>(old: bool) {
        let numbers = noise(1500, 7);
        let run = |filter: &mut Filter<W>| -> Vec<i64> {
            let numbers = numbers.iter().map(|&n| W::Sum::from_i64(n.into()));
            numbers.map(|n| filter.next(n).to_i64()).collect()
        };
        let mut filter = Filter::<W>::new(32, 10, old);
        let first = run(&mut filter);
        assert_ne!(first, run(&mut filter));
        filter.reset();
        assert_eq!(first, run(&mut filter));
    }
    check::<Narrow>(false);
    check::<Narrow>(true);
    check::<Mixed>(false);
    check::<Wide>(false);
}
