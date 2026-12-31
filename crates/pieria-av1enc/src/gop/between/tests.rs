use super::plan::{Step, steps};

/// The pictures of a group in the order its steps code them, and in the order they
/// show them: a picture coded and shown at once counts in both.
fn orders(count: usize) -> (Vec<usize>, Vec<usize>) {
    let (mut coded, mut shown) = (Vec::new(), Vec::new());
    for step in steps(count) {
        match step {
            Step::Code { picture, leaf, .. } => {
                coded.push(picture);
                if leaf || count == 1 {
                    shown.push(picture);
                }
            }
            Step::Show { picture } => shown.push(picture),
        }
    }
    (coded, shown)
}

#[test]
fn a_group_codes_its_last_picture_first_and_shows_every_picture_in_order() {
    assert_eq!(orders(1), (vec![0], vec![0]));
    assert_eq!(orders(2), (vec![1, 0], vec![0, 1]));
    assert_eq!(orders(4), (vec![3, 1, 0, 2], vec![0, 1, 2, 3]));
    let (coded, shown) = orders(8);
    assert_eq!(coded, [7, 3, 1, 0, 2, 5, 4, 6]);
    assert_eq!(shown, [0, 1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn a_picture_between_is_coded_after_the_two_it_predicts_from() {
    for count in [2, 4, 8] {
        let mut coded = Vec::new();
        for step in steps(count) {
            let Step::Code {
                picture,
                last,
                back,
                ..
            } = step
            else {
                continue;
            };
            assert!(last.is_none_or(|l| l < picture && coded.contains(&l)));
            assert!(back.is_none_or(|b| b > picture && coded.contains(&b)));
            coded.push(picture);
        }
        assert_eq!(coded.len(), count);
    }
}
