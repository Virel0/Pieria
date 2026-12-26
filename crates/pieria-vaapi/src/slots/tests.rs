use super::*;

/// Surfaces that are numbers.
fn numbered(total: u32, slots: usize) -> Slots<u32> {
    Slots::new((0..total).map(Arc::new).collect(), slots)
}

fn at(slots: &Slots<u32>, slot: usize) -> u32 {
    **slots.get(slot).unwrap()
}

#[test]
fn a_slot_keeps_its_surface_while_nobody_else_holds_it() {
    let mut slots = numbered(4, 3);
    for _ in 0..5 {
        assert!(slots.renew(1));
        assert_eq!(at(&slots, 1), 1);
    }
    assert!(!slots.renew(3), "there's no such slot");
}

#[test]
fn a_slot_whose_surface_is_lent_moves_to_a_spare_one() {
    let mut slots = numbered(5, 3);
    let lent = slots.lend(1).unwrap();
    assert_eq!(*lent, 1);
    assert_eq!(at(&slots, 1), 1, "still a reference until it's written");
    assert!(slots.renew(1));
    assert_ne!(at(&slots, 1), 1, "the encoder reads the first");
    // Once given back it's a spare again.
    let other = slots.lend(1).unwrap();
    drop(lent);
    assert!(slots.renew(1));
    assert_eq!(at(&slots, 1), 1);
    drop(other);
}

#[test]
fn lends_no_more_than_the_spares_can_stand_in_for() {
    let mut slots = numbered(5, 3);
    let first = slots.lend(0).unwrap();
    let again = slots.lend(0).unwrap();
    let second = slots.lend(1).unwrap();
    assert!(slots.lend(2).is_none(), "a third slot would have no spare");
    drop((first, second));
    assert!(slots.lend(2).is_some(), "one was given back");
    drop(again);
    assert!(numbered(3, 3).lend(0).is_none(), "no spares, no lending");
}

/// Whatever is lent, given back and written, in whatever order: a slot always has a surface to
/// write, and it is never one that's lent or another slot's.
#[test]
fn never_writes_a_surface_somebody_reads_and_never_runs_dry() {
    for spare in 0..6 {
        let mut slots = numbered(4 + spare, 4);
        let mut lent: Vec<Arc<u32>> = Vec::new();
        let mut random = 12_345_u32;
        let mut below = |n: usize| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (random >> 16) as usize % n
        };
        let mut most = 0;
        for _ in 0..20_000 {
            let slot = below(4);
            match below(3) {
                0 => lent.extend(slots.lend(slot)),
                1 if !lent.is_empty() => drop(lent.swap_remove(below(lent.len()))),
                _ => {
                    assert!(slots.renew(slot), "no surface to write");
                    let written = at(&slots, slot);
                    assert!(lent.iter().all(|l| **l != written), "lent, and written");
                    let others = (0..4).filter(|&s| at(&slots, s) == written).count();
                    assert_eq!(others, 1, "another slot's");
                }
            }
            most = most.max(lent.len());
        }
        assert!(most >= spare as usize, "{spare} spares were never all used");
    }
}

#[test]
fn spares_stay_within_the_limits() {
    let limits = Limits::default();
    // 1920x1088 takes 3 MB at 8 bits, 3840x2160 25 MB at 10, 7680x4320 100 MB.
    assert_eq!(spares(&limits, ([1920, 1080], 1), 8), 8);
    assert_eq!(spares(&limits, ([3840, 2160], 2), 8), 8);
    assert_eq!(spares(&limits, ([3840, 2160], 2), 30), 10);
    assert_eq!(spares(&limits, ([7680, 4320], 2), 8), 0);
    let tight = Limits {
        max_allocation: 4 << 20,
        ..limits
    };
    assert_eq!(spares(&tight, ([1920, 1080], 1), 8), 5);
    assert_eq!(spares(&tight, ([3840, 2160], 2), 8), 0);
    assert_eq!(spares(&tight, ([0, 1080], 1), 8), 0);
}
