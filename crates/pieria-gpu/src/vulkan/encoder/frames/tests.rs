use super::*;

/// A slot whose staging buffer is `staging`, with no Vulkan objects.
fn slot(staging: &mut [u8], busy: bool) -> Slot {
    let mapped = |pointer: *mut u8, size: usize| Mapped {
        buffer: vk::Buffer::null(),
        pointer,
        size: size as u64,
    };
    Slot {
        staging: mapped(staging.as_mut_ptr(), staging.len()),
        source: vk::Image::null(),
        source_view: vk::ImageView::null(),
        bitstream: mapped(std::ptr::null_mut(), 0),
        transfer_commands: vk::CommandBuffer::null(),
        encode_commands: vk::CommandBuffer::null(),
        copied: vk::Semaphore::null(),
        encoded: vk::Fence::null(),
        busy,
        recorded: None,
    }
}

#[test]
fn refuses_to_fill_a_slot_still_encoding() {
    let mut staging = [9u8; 36];
    let busy = slot(&mut staging, true);
    assert_eq!(
        fill_slot(&busy, &[1; 12], [4, 2], [6, 4]),
        Err(EncodeError::Output("a slot filled while still encoding"))
    );
    assert_eq!(
        staging, [9; 36],
        "the buffer the GPU may be reading is left alone"
    );
}

#[test]
fn fills_a_free_slot_padded_to_the_coded_size() {
    let mut staging = [0u8; 36];
    let free = slot(&mut staging, false);
    let picture = [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40];
    assert_eq!(fill_slot(&free, &picture, [4, 2], [6, 4]), Ok(()));
    assert_eq!(&staging[..6], &[1, 2, 3, 4, 4, 4]);
    assert_eq!(
        &staging[18..24],
        &[5, 6, 7, 8, 8, 8],
        "the last row repeated"
    );
    assert_eq!(&staging[24..30], &[10, 20, 30, 40, 30, 40]);
}
