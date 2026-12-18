use std::cell::RefCell;
use std::rc::Rc;

use pieria_gpu::picture::burn::Bitmap;

use super::*;

const AMD: u32 = 0x1002;

fn listed(devices: &[(&str, u32)]) -> Vec<(String, u32)> {
    devices.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect()
}

#[test]
fn pictures_are_processed_on_the_decoding_gpus_vulkan_device() {
    // The processor's own GPU first, as a machine with both lists them: never that one.
    let both = listed(&[("Integrated", AMD), ("Card", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &both), Some(1));
    // CUDA's name isn't Vulkan's: the one NVIDIA device there is.
    assert_eq!(vulkan_device("Card (CUDA's name)", &both), Some(1));
    // Two cards: the one of the decoder's name.
    let two = listed(&[("Card A", NVIDIA), ("Card B", NVIDIA)]);
    assert_eq!(vulkan_device("Card B", &two), Some(1));
}

#[test]
fn no_device_is_guessed() {
    // No NVIDIA device, even one of the same name.
    assert_eq!(vulkan_device("Card", &listed(&[("Card", AMD)])), None);
    assert_eq!(vulkan_device("Card", &[]), None);
    // Two NVIDIA devices and neither, or both, of the decoder's name.
    let two = listed(&[("Card A", NVIDIA), ("Card B", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &two), None);
    let twins = listed(&[("Card", NVIDIA), ("Card", NVIDIA)]);
    assert_eq!(vulkan_device("Card", &twins), None);
}

fn host(vulkan: &OnceCell<Gpu>) -> Host<'_> {
    Host {
        vulkan,
        limits: Limits::default(),
        process: None,
        overlays: None,
        shader: None,
        shown: 0,
    }
}

#[test]
fn a_pictures_depth_follows_its_bytes() {
    let frame = |data: &'static [u8]| Frame {
        size: [2, 2],
        data,
        order: 0,
        tag: None,
    };
    assert_eq!(depth_of(&frame(&[0; 6])), 8);
    assert_eq!(depth_of(&frame(&[0; 12])), 10);
}

#[test]
fn unprocessed_pictures_pass_as_decoded_with_their_tags() {
    let vulkan = OnceCell::new();
    let mut host = host(&vulkan);
    let data = [7_u8; 6];
    let frame = Frame {
        size: [2, 2],
        data: &data,
        order: 5,
        tag: Some(9),
    };
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        got.push((f.size, f.data.to_vec(), f.order, f.tag));
        Ok(())
    };
    host.picture(&frame, ("Card", Some(8)), &mut sink)
        .map_err(|s| s.failure.message)
        .unwrap();
    assert_eq!(got, [([2, 2], data.to_vec(), 5, Some(9))]);
    // Vulkan was never opened for it.
    assert!(vulkan.get().is_none());
}

/// A picture's index, tag and size, as bitmaps for it were asked for.
type Request = (u64, Option<u64>, [u32; 2]);

/// Overlays that note what they're asked for and burn nothing in.
struct Asked(Rc<RefCell<Vec<Request>>>);

impl Overlays for Asked {
    fn bitmaps(&mut self, _: u64, _: [u32; 2]) -> Result<Vec<Bitmap>, DecodeError> {
        panic!("asked without the picture's tag");
    }
    fn tagged_bitmaps(
        &mut self,
        index: u64,
        tag: Option<u64>,
        size: [u32; 2],
    ) -> Result<Vec<Bitmap>, DecodeError> {
        self.0.borrow_mut().push((index, tag, size));
        Ok(Vec::new())
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU whose Vulkan driver runs compute shaders"]
fn processed_pictures_keep_their_tags_and_ask_for_bitmaps_by_them() {
    let limits = Limits::default();
    let name = pieria_gpu::capabilities(&limits)
        .devices
        .into_iter()
        .find(|d| d.vendor_id == NVIDIA)
        .map(|d| d.name)
        .expect("an NVIDIA device");
    let vulkan = OnceCell::new();
    let mut host = host(&vulkan);
    host.process = Some(Process {
        size: Some([32, 16]),
        ..Process::default()
    });
    let asked = Rc::new(RefCell::new(Vec::new()));
    host.overlays = Some(Box::new(Asked(asked.clone())));
    // A grey 64x32 NV12 picture, twice, out of order by tag as B pictures come.
    let data = vec![128_u8; 64 * 32 * 3 / 2];
    let mut got = Vec::new();
    for (order, tag) in [(0, 4_u64), (1, 2)] {
        let frame = Frame {
            size: [64, 32],
            data: &data,
            order,
            tag: Some(tag),
        };
        let mut sink = |f: &Frame<'_>| {
            got.push((f.size, f.data.len(), f.order, f.tag));
            assert!(f.data.iter().all(|&v| v == 128), "grey stays grey");
            Ok(())
        };
        host.picture(&frame, (&name, None), &mut sink)
            .map_err(|s| s.failure.message)
            .unwrap();
    }
    let bytes = 32 * 16 * 3 / 2;
    assert_eq!(
        got,
        [([32, 16], bytes, 0, Some(4)), ([32, 16], bytes, 1, Some(2))]
    );
    assert_eq!(
        *asked.borrow(),
        [(0, Some(4), [32, 16]), (1, Some(2), [32, 16])]
    );
}
