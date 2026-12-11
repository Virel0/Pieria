use super::*;

/// A 6x4 NV12 image with a pitch of 8, each luma byte its own position (16 * row + column) and
/// each chroma byte 100 + its position.
fn image() -> (Image, Vec<u8>) {
    let mut data = vec![0u8; 8 * 4 + 8 * 2];
    for r in 0..4 {
        for c in 0..8 {
            data[r * 8 + c] = (16 * r + c) as u8;
        }
    }
    for r in 0..2 {
        for c in 0..8 {
            data[32 + r * 8 + c] = (100 + 16 * r + c) as u8;
        }
    }
    let image = Image {
        width: 6,
        height: 4,
        data_size: data.len() as u32,
        num_planes: 2,
        pitches: [8, 8, 0],
        offsets: [0, 32, 0],
        ..Image::default()
    };
    (image, data)
}

#[test]
fn copies_a_cropped_picture_without_padding() {
    let (image, data) = image();
    let crop = Crop {
        origin: [2, 2],
        size: [4, 2],
        bytes: 1,
    };
    let mut out = Vec::new();
    copy(&image, &data, &crop, &mut out).unwrap();
    assert_eq!(out.len() as u64, crop.len());
    assert_eq!(out, [34, 35, 36, 37, 50, 51, 52, 53, 118, 119, 120, 121]);
}

#[test]
fn rounds_odd_sizes_up_in_chroma() {
    let (image, data) = image();
    let crop = Crop {
        origin: [0, 0],
        size: [3, 3],
        bytes: 1,
    };
    let mut out = Vec::new();
    copy(&image, &data, &crop, &mut out).unwrap();
    assert_eq!(out.len() as u64, crop.len());
    assert_eq!(&out[9..], [100, 101, 102, 103, 116, 117, 118, 119]);
}

#[test]
fn refuses_planes_past_the_mapped_bytes() {
    let (mut image, data) = image();
    let crop = Crop {
        origin: [0, 0],
        size: [6, 4],
        bytes: 1,
    };
    let mut out = Vec::new();
    image.offsets[1] = 40;
    assert!(copy(&image, &data, &crop, &mut out).is_err());
    image.offsets[1] = 32;
    image.pitches[0] = u32::MAX;
    assert!(copy(&image, &data, &crop, &mut out).is_err());
    image.pitches[0] = 8;
    image.num_planes = 1;
    assert!(copy(&image, &data, &crop, &mut out).is_err());
    image.num_planes = 2;
    image.width = 5;
    assert!(copy(&image, &data, &crop, &mut out).is_err());
    let odd = Crop {
        origin: [1, 0],
        ..crop
    };
    image.width = 6;
    assert!(copy(&image, &data, &odd, &mut out).is_err());
    copy(&image, &data, &crop, &mut out).unwrap();
}
