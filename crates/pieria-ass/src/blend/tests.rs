use super::*;

fn image(x: i32, y: i32, width: u32, height: u32, pixel: [u8; 4], alpha: u8) -> Image {
    Image {
        x,
        y,
        width,
        height,
        pixels: pixel.repeat((width * height) as usize).into(),
        alpha,
    }
}

#[test]
fn lays_pictures_over_the_frame() {
    let mut frame = [10, 20, 30, 255].repeat(4 * 3);
    let images = [
        image(1, 1, 2, 1, [255, 0, 0, 255], 255),
        image(-1, 0, 2, 1, [0, 128, 0, 128], 255),
        image(3, 2, 5, 5, [0, 0, 200, 255], 128),
    ];
    blend(&mut frame, 4, 3, &images);
    let at = |x: usize, y: usize| &frame[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
    assert_eq!(at(1, 1), [255, 0, 0, 255]);
    assert_eq!(at(2, 1), [255, 0, 0, 255]);
    assert_eq!(
        at(0, 0),
        [5, 138, 15, 255],
        "half see-through, clipped at the left"
    );
    assert_eq!(at(1, 0), [10, 20, 30, 255]);
    assert_eq!(at(3, 2), [5, 10, 115, 255], "the picture at half strength");
    assert_eq!(at(0, 2), [10, 20, 30, 255]);
}

#[test]
fn leaves_a_frame_of_the_wrong_size_alone() {
    let mut frame = vec![0u8; 10];
    blend(&mut frame, 4, 3, &[image(0, 0, 1, 1, [255; 4], 255)]);
    assert_eq!(frame, vec![0u8; 10]);
}

#[test]
fn moves_pictures_and_cuts_them_to_the_frame() {
    let mut picture = image(0, 5, 2, 4, [1, 2, 3, 4], 200);
    picture.pixels = (0..32).collect::<Vec<u8>>().into();
    let same = moved(&picture, 0, (10, 10)).unwrap();
    assert_eq!(same, picture);
    let up = moved(&picture, -2, (10, 10)).unwrap();
    assert_eq!((up.y, up.height, up.pixels.len()), (3, 4, 32));
    let cut = moved(&picture, -7, (10, 10)).unwrap();
    assert_eq!((cut.y, cut.height), (0, 2));
    assert_eq!(cut.pixels[..], (16..32).collect::<Vec<u8>>()[..]);
    let below = moved(&picture, 3, (10, 10)).unwrap();
    assert_eq!((below.y, below.height), (8, 2));
    assert!(moved(&picture, 20, (10, 10)).is_none());
    assert!(moved(&picture, -20, (10, 10)).is_none());
}

#[test]
fn clips_pictures_whatever_their_place_and_size_say() {
    let mut frame = [9u8; 4].repeat(16);
    let before = frame.clone();
    let mut odd = image(-5, 0, 2, 2, [255; 4], 255);
    blend(&mut frame, 4, 4, &[odd.clone()]);
    odd.x = i32::MIN;
    odd.y = i32::MIN;
    blend(&mut frame, 4, 4, &[odd.clone()]);
    odd.x = i32::MAX;
    blend(&mut frame, 4, 4, &[odd.clone()]);
    assert_eq!(frame, before);
    // A height far past the pixels it holds: only the rows it holds are laid.
    let mut tall = image(0, 0, 2, 1, [255; 4], 255);
    tall.height = u32::MAX;
    blend(&mut frame, 4, 4, &[tall]);
    assert_eq!(&frame[..8], [255; 8]);
    assert_eq!(&frame[16..], &before[16..]);
    let mut huge = vec![0u8; 16];
    blend(
        &mut huge,
        u32::MAX,
        u32::MAX,
        &[image(0, 0, 1, 1, [255; 4], 255)],
    );
    assert_eq!(huge, vec![0u8; 16]);
}
