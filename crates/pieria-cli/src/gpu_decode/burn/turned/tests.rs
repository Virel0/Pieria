use super::*;

fn bitmap(at: [i32; 2], [width, height]: [u32; 2], pixels: &Arc<[u8]>) -> Bitmap {
    Bitmap {
        x: at[0],
        y: at[1],
        width,
        height,
        pixels: Arc::clone(pixels),
        alpha: 200,
    }
}

#[test]
fn a_bitmap_comes_out_upright_once_the_picture_is_turned() {
    // 3 by 1 pixels, 2 from the left and 5 from the top of an upright picture of 6 by 8, coded as
    // 8 by 6.
    let pixels: Arc<[u8]> = (0..12).collect();
    for (rotation, mirrored) in [
        (90, false),
        (-90, false),
        (180, false),
        (90, true),
        (0, true),
    ] {
        let turn = Turn::new(rotation, mirrored).unwrap();
        let mut turned = Turned::new(turn);
        let coded = turn.sides([6, 8]);
        assert_eq!(turned.upright(coded), [6, 8]);
        let laid = turned.laid(vec![bitmap([2, 5], [3, 1], &pixels)], [6, 8]);
        // Laid over the coded picture, which is then turned.
        let [across, down] = coded.map(|side| side as usize);
        let mut picture = vec![0xFF; across * down * 4];
        let b = &laid[0];
        assert_eq!(b.alpha, 200);
        for (y, line) in b.pixels.chunks(b.width as usize * 4).enumerate() {
            let at = ((b.y as usize + y) * across + b.x as usize) * 4;
            picture[at..at + line.len()].copy_from_slice(line);
        }
        let mut upright = vec![0; picture.len()];
        turn.plane::<4>((&picture, across), [across, down], &mut upright);
        let mut want = vec![0xFF; upright.len()];
        let at = (5 * 6 + 2) * 4;
        want[at..at + 12].copy_from_slice(&pixels);
        assert_eq!(upright, want, "{rotation} {mirrored}");
    }
}

#[test]
fn what_still_shows_keeps_its_pixels() {
    let mut turned = Turned::new(Turn::new(90, false).unwrap());
    let [one, other]: [Arc<[u8]>; 2] = [(0..16).collect(), (16..32).collect()];
    let mut lay = |of: &[&Arc<[u8]>]| -> Vec<Arc<[u8]>> {
        let drawn = of.iter().map(|p| bitmap([0, 0], [4, 1], p)).collect();
        let laid = turned.laid(drawn, [6, 8]);
        laid.into_iter().map(|b| b.pixels).collect()
    };
    let first = lay(&[&one]);
    // Moved on, and twice in one picture.
    let next = lay(&[&other, &one, &one]);
    assert!(Arc::ptr_eq(&first[0], &next[1]) && Arc::ptr_eq(&next[1], &next[2]));
    assert!(!Arc::ptr_eq(&next[0], &next[1]));
    // Forgotten once a picture goes without.
    lay(&[&other]);
    assert!(!Arc::ptr_eq(&lay(&[&one])[0], &first[0]));
}
