use super::*;
use crate::craft::test_frame;

#[test]
fn the_stack_adds_weights_of_equal_candidates_and_sorts_by_them() {
    let mut st = MvStack::default();
    st.add([[8, 8], [0, 0]], 1, 2);
    st.add([[16, 0], [0, 0]], 1, 4);
    st.add([[8, 8], [5, 5]], 1, 6);
    assert_eq!((st.found, st.weights[0], st.weights[1]), (2, 8, 4));
    // For two lists the second vectors must be the same too.
    st.add([[8, 8], [5, 5]], 2, 1);
    assert_eq!(st.found, 3);
    st.weights[2] = 9;
    st.sort(0, 3);
    assert_eq!(st.mvs[0], [[8, 8], [5, 5]]);
    assert_eq!(&st.weights[..3], &[9, 8, 4]);
    // No more than eight.
    for i in 0..20 {
        st.add([[i, 100], [0, 0]], 1, 1);
    }
    assert_eq!(st.found, STACK_SIZE);
}

#[test]
fn vectors_lose_the_bits_the_frame_does_not_have() {
    test_frame(|f| {
        // The test frame has neither high precision vectors nor whole-sample ones.
        assert_eq!(f.lower_precision([5, -5]), [4, -4]);
        assert_eq!(f.lower_precision([6, -6]), [6, -6]);
    });
}

#[test]
fn only_modes_with_a_new_vector_count_as_new() {
    assert!(has_newmv(imode::NEWMV) && has_newmv(imode::NEAR_NEWMV) && has_newmv(imode::NEW_NEWMV));
    assert!(!has_newmv(imode::NEARESTMV) && !has_newmv(imode::GLOBAL_GLOBALMV));
    assert!(!has_newmv(imode::NEAR_NEARMV));
}
