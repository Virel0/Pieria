use std::io::Cursor;
use std::path::PathBuf;

use pieria_headers::nal::annex_b;

use super::*;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_every_option() {
    let o = options(&args("in.h264 -o out.yuv --device 1")).unwrap();
    assert_eq!(
        (o.input.to_str(), o.output.to_str(), o.device),
        (Some("in.h264"), Some("out.yuv"), Some(1))
    );
    let o = options(&args("in.h264 -o out.yuv")).unwrap();
    assert_eq!(o.device, None);
}

#[test]
fn refuses_what_it_does_not_understand() {
    for bad in [
        "in.h264",
        "in.h264 out.yuv",
        "in.h264 -o",
        "in.h264 -o out.yuv --device",
        "in.h264 -o out.yuv --device one",
        "in.h264 -o out.yuv --format y4m",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

/// Every unit of `data`, read a few bytes at a time.
fn units(data: &[u8], limits: &Limits) -> io::Result<Vec<Vec<u8>>> {
    /// A reader that gives at most three bytes a call, to split start codes across reads.
    struct Trickle<'a>(&'a [u8]);
    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(self.0.len()).min(3);
            out[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }
    let mut reader = Units::new(Trickle(data), limits);
    let mut all = Vec::new();
    while let Some(unit) = reader.next_unit()? {
        all.push(unit);
    }
    assert_eq!(reader.bytes, data.len() as u64);
    Ok(all)
}

#[test]
fn splits_a_stream_as_the_headers_crate_does() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264/pyramid.h264");
    let data = std::fs::read(path).unwrap();
    let ours = units(&data, &Limits::default()).unwrap();
    let theirs: Vec<Vec<u8>> = annex_b(&data).into_iter().map(<[u8]>::to_vec).collect();
    assert!(theirs.len() > 18);
    assert_eq!(ours, theirs);
    // Bytes before the first start code are skipped; four-byte start codes and trailing zeros
    // are taken off.
    let odd = [
        7, 0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 0, 1, 0x65, 3, 0, 0,
    ];
    let ours = units(&odd, &Limits::default()).unwrap();
    assert_eq!(ours, vec![vec![0x67, 1], vec![0x68, 2], vec![0x65, 3]]);
    assert!(
        units(&[1, 2, 3, 0, 0], &Limits::default())
            .unwrap()
            .is_empty()
    );
    let mut reader = Units::new(Cursor::new(Vec::new()), &Limits::default());
    assert_eq!(reader.next_unit().unwrap(), None);
}

#[test]
fn refuses_a_unit_past_the_limits() {
    let mut data = vec![0, 0, 1];
    data.extend(std::iter::repeat_n(5u8, 3 << 20));
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let mut reader = Units::new(Cursor::new(data), &limits);
    let e = reader.next_unit().unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn maps_each_error_to_its_status() {
    let code = |e| failure(e).code;
    assert_eq!(code(DecodeError::Unsupported("no".to_owned())), 4);
    assert_eq!(code(DecodeError::Write(io::ErrorKind::StorageFull)), 1);
    assert_eq!(code(DecodeError::Vulkan("vkCreateDevice", -3)), 5);
    assert_eq!(code(DecodeError::Timeout), 5);
    assert_eq!(code(DecodeError::Internal("bad")), 5);
}

#[test]
fn says_why_when_no_gpu_can_decode() {
    // On a machine without Vulkan (CI) the command stops with status 4; with a GPU that decodes
    // H.264, a 10-bit 4:4:4 stream is still refused with 4.
    let dir = std::env::temp_dir().join(format!("pieria-gpu-decode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264/high444.h264");
    let command = vec![
        input.into_os_string(),
        OsString::from("-o"),
        dir.join("out.yuv").into_os_string(),
    ];
    let result = run(&command);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.map_err(|f| f.code), Err(4));
}
