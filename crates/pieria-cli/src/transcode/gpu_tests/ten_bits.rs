//! H.264 of 10 bits, decoded on the processor, its pictures processed and encoded on a GPU.

use super::{MS, check_ts, run};

#[test]
#[ignore = "needs a GPU that encodes H.264, a Vulkan device too"]
fn transcodes_ten_bit_h264_as_it_is_and_scaled() {
    let name = "stills/h264-share-10bit-96x64.mkv";
    for (extra, size) in [(&[][..], (96, 64)), (&["--height", "128"], (192, 128))] {
        let args = [&["--codec", "h264", "--qp", "30"], extra].concat();
        // 10 pictures each: an encoder may put an IDR picture of its own after 12.
        let starts: Vec<i64> = (0..6).map(|n| n * 2000 * MS).collect();
        let listed: Vec<String> = starts.iter().map(i64::to_string).collect();
        let (dir, summary) = run("h264-10bit", name, &listed.join(","), &args);
        assert_eq!((summary.width, summary.height), size);
        assert_eq!((summary.decode_api, summary.bit_depth), ("cpu", 8));
        check_ts(&dir, name, &starts, 0, false);
        let _ = std::fs::remove_dir_all(dir);
    }
}
