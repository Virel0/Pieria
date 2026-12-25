use std::collections::VecDeque;

use pieria_core::Limits;

use super::super::open;
use super::{IN_FLIGHT, Pending, free_slot};
use crate::decode::{DecodeError, Frame};
use crate::picture::burn::{Bitmap, Coding};
use crate::picture::{Colour, Filter, Layout, Matrix, Settings, Siting};

/// A picture submitted from `slot`.
fn pending(slot: usize) -> Pending {
    Pending {
        slot,
        order: 0,
        tag: None,
    }
}

#[test]
fn a_picture_takes_a_slot_no_other_holds() {
    let mut held = VecDeque::new();
    // One at a time, the first slot serves every picture, and no other is made.
    assert_eq!(free_slot(&held), 0);
    held.push_back(pending(0));
    assert_eq!(free_slot(&held), 1);
    held.push_back(pending(1));
    held.push_back(pending(2));
    // The oldest handed on, its slot is the free one.
    held.pop_front();
    assert_eq!(free_slot(&held), 0);
    held.push_back(pending(0));
    held.pop_front();
    assert_eq!(free_slot(&held), 1);
}

/// An 8-bit picture of `size`, no two of different `seed` alike.
fn picture(size: [u32; 2], seed: u32) -> Vec<u8> {
    let samples = size[0] * size[1] * 3 / 2;
    (0..samples)
        .map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed * 977) >> 13) as u8)
        .collect()
}

/// A half-transparent square of `side` pixels, `side` of its own colour.
fn square(side: u32) -> Bitmap {
    let pixel = [side as u8 / 2, 40, 90, 128];
    Bitmap {
        x: 10,
        y: 6,
        width: side,
        height: side,
        pixels: pixel.repeat((side * side) as usize).into(),
        alpha: 255,
    }
}

/// Needs a GPU whose Vulkan driver runs compute shaders, as `vulkan::compute`'s tests say.
/// Pictures queued come out as they do one at a time, with their own bitmaps burned in (larger
/// from one to the next, so the composite's buffers grow with pictures on the GPU), in order,
/// with their tags, once [`IN_FLIGHT`] are on the GPU and no sooner; and stopping the burn-in with
/// pictures on the GPU leaves them as they were asked for.
#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn queued_pictures_come_out_as_they_do_one_at_a_time() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let layout = |size| Layout {
            size,
            bit_depth: 8,
            full_range: false,
            siting: Siting::Left,
        };
        let settings = Settings {
            input: layout([640, 360]),
            output: layout([426, 240]),
            filter: Filter::Bicubic,
            colour: Colour::Keep,
        };
        let opened = || match open(&gpu.0, None, &settings, &Limits::default()) {
            Ok(p) => p,
            Err(DecodeError::Unsupported(why)) => panic!("no device runs the shaders: {why}"),
            Err(e) => panic!("{e}"),
        };
        let coding = Coding {
            matrix: Matrix::Bt709,
            full_range: false,
        };
        let pictures: Vec<_> = (0..12).map(|n| picture([640, 360], n)).collect();
        let bitmaps = |n: usize| vec![square(8 << (n / 2))];

        let mut alone = Vec::new();
        let mut one = opened();
        one.set_burn_in(Some(coding)).unwrap();
        for (n, data) in pictures.iter().enumerate() {
            let mut sink = |f: &Frame<'_>| {
                alone.push((f.order, Some(n as u64 + 100), f.data.to_vec()));
                Ok(())
            };
            one.process_with(data, n as i32, &bitmaps(n), &mut sink)
                .unwrap();
        }

        let mut queued = Vec::new();
        let mut many = opened();
        many.set_burn_in(Some(coding)).unwrap();
        for (n, data) in pictures.iter().enumerate() {
            let frame = Frame {
                size: [640, 360],
                data,
                order: n as i32,
                tag: Some(n as u64 + 100),
            };
            let mut sink = |f: &Frame<'_>| {
                queued.push((f.order, f.tag, f.data.to_vec()));
                Ok(())
            };
            many.queue(&frame, &bitmaps(n), &mut sink).unwrap();
            assert_eq!(queued.len(), (n + 1).saturating_sub(IN_FLIGHT));
        }
        many.set_burn_in(None).unwrap();
        let mut sink = |f: &Frame<'_>| {
            queued.push((f.order, f.tag, f.data.to_vec()));
            Ok(())
        };
        many.finish(&mut sink).unwrap();
        assert_eq!(queued.len(), alone.len());
        assert!(queued == alone, "a queued picture differs");
        assert!(alone.windows(2).all(|w| w[0].2 != w[1].2));
        assert_eq!(many.shader_time().is_some(), one.shader_time().is_some());
    });
}
