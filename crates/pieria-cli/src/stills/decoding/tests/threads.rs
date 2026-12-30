//! How many threads the processor's decoders get where the host gives no count.

use super::*;

#[test]
fn h264_and_vp9_take_fewer_threads_for_stills() {
    let keyframes = Plan::Keyframes {
        every_ns: 1,
        from_ns: 0,
    };
    let window = Plan::Window {
        from_ns: 0,
        until_ns: 1,
    };
    let at_most = |default: Threads, most: usize| Some(default.get().min(most));
    for (plan, most) in [(keyframes, 3), (window, 11)] {
        let count = |codec| fewer(codec, plan).map(Threads::get);
        let h264 = pieria_h264::default_threads();
        assert_eq!(count(GpuCodec::H264), at_most(h264, most));
        let vp9 = pieria_vp9::default_threads();
        assert_eq!(count(GpuCodec::Vp9), at_most(vp9, 8));
        assert_eq!(count(GpuCodec::H265), None);
        assert_eq!(count(GpuCodec::Av1), None);
    }
}
