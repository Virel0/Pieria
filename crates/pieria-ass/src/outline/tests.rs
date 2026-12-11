use super::*;
use crate::fonts::tests::lato;

#[test]
fn keeps_at_most_max_scalers() {
    let fonts = Fonts::new(lato(), None);
    let mut scalers = Scalers::default();
    for size in 0..100 {
        assert!(scalers.get(&fonts, size % 2, 10.0 + size as f32).is_some());
    }
    assert_eq!(scalers.len(), MAX_SCALERS);
    // The newest are kept.
    assert!(
        scalers
            .scalers
            .iter()
            .any(|(k, _)| *k == (1, 109.0f32.to_bits()))
    );
    assert!(scalers.get(&fonts, 7, 10.0).is_none(), "no such face");
}
