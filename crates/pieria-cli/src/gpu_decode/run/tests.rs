use pieria_gpu::decode::Frame;

use super::*;

/// A decoder that puts out one frame a unit, frame n holding the byte n, and stops with
/// `stop` once it has put out `fail_after` frames.
struct Fake {
    put_out: u8,
    fail_after: Option<u8>,
    stop: fn() -> Stopped,
}

impl Backend for Fake {
    fn push(&mut self, _unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        if self.fail_after == Some(self.put_out) {
            return Err((self.stop)());
        }
        let data = [self.put_out];
        sink(&Frame {
            size: [1, 1],
            data: &data,
            order: i32::from(self.put_out),
            tag: None,
        })
        .map_err(|_| Stopped::from(Failure::new(1, "write")))?;
        self.put_out += 1;
        Ok(())
    }
    fn finish(&mut self, _sink: &mut Sink<'_>) -> Result<(), Stopped> {
        Ok(())
    }
}

/// Feeds `units` units to `backend`, passing over the first `skip` frames, into `out`.
fn run(backend: &mut Fake, units: u8, skip: u64, out: &mut Vec<u8>) -> Result<u64, Stopped> {
    let mut left = (1..units).map(|_| vec![0_u8]);
    let mut next = || Ok(left.next());
    let mut sink = |frame: &Frame<'_>| {
        out.extend_from_slice(frame.data);
        Ok(())
    };
    feed(backend, Some(vec![0]), &mut next, skip, &mut sink)
}

fn gpu_failed() -> Stopped {
    Stopped::vulkan_av1(DecodeError::Failed(1_000_331_003))
}

#[test]
fn a_takeover_goes_on_after_the_frames_written_without_writing_any_twice() {
    let mut out = Vec::new();
    let mut vulkan = Fake {
        put_out: 0,
        fail_after: Some(3),
        stop: gpu_failed,
    };
    let stopped = run(&mut vulkan, 6, 0, &mut out).err().unwrap();
    let written = out.len() as u64;
    assert_eq!(written, 3);
    assert!(stopped.nvdec_takes_over(written));
    let mut nvdec = Fake {
        put_out: 0,
        fail_after: None,
        stop: gpu_failed,
    };
    // NVDEC decodes all six frames again and hands on only the last three.
    assert_eq!(run(&mut nvdec, 6, written, &mut out).ok(), Some(6));
    assert_eq!(out, [0, 1, 2, 3, 4, 5]);
}

#[test]
fn nvdec_takes_over_where_vulkan_failed_or_could_not_decode_the_stream() {
    assert!(gpu_failed().nvdec_takes_over(40));
    assert!(Stopped::vulkan_av1(DecodeError::Timeout).nvdec_takes_over(40));
    assert!(Stopped::vulkan_av1(DecodeError::Vulkan("vkQueueSubmit", -4)).nvdec_takes_over(1));
    let refused = Stopped::vulkan_av1(DecodeError::Unsupported("12 bits".to_owned()));
    assert!(refused.nvdec_takes_over(0));
    assert!(!refused.nvdec_takes_over(1));
    for e in [
        DecodeError::Write(io::ErrorKind::BrokenPipe),
        DecodeError::Internal("a bug"),
    ] {
        assert!(!Stopped::vulkan_av1(e).nvdec_takes_over(0));
    }
    assert!(!Stopped::from(Failure::new(5, "NVDEC failed")).nvdec_takes_over(0));
}
