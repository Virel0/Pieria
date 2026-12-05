use std::path::Path;

use super::*;
use crate::file::read;

fn test_file(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Where each frame of the file `data` starts, decoding them one after another.
fn frame_starts(data: &[u8], file: &FlacFile) -> Vec<u64> {
    let mut decoder = FrameDecoder::new(Some(file.info), Limits::default());
    let mut at = file.audio_at as usize;
    let mut starts = Vec::new();
    while at < data.len() {
        let (_, len) = decoder.decode(&data[at..]).unwrap();
        starts.push(at as u64);
        at += len;
    }
    starts
}

/// What the reading thread hands on for `data`: each frame's start and bytes.
fn split_all(data: &[u8], file: &FlacFile) -> Vec<(u64, Vec<u8>)> {
    let spare = Spare::default();
    let jobs = pipeline::read_ahead(
        pipeline::Batch {
            items: 1,
            bytes: 0,
            weigh: |_: &Job| 0,
        },
        |feed| split(data, file, &Limits::default(), &spare, feed),
        |drain| drain.collect::<Result<Vec<_>, _>>().unwrap(),
    )
    .unwrap();
    let mut frames = Vec::new();
    for job in jobs {
        let mut start = 0;
        for (at, end) in job.frames {
            frames.push((at, job.bytes[start..end].to_vec()));
            start = end;
        }
    }
    frames
}

#[test]
fn the_reading_thread_finds_every_frame_without_decoding() {
    for name in [
        "level-8.flac",
        "channels-8.flac",
        "bits-32.flac",
        "block-65535.flac",
        "one-sample.flac",
    ] {
        let data = test_file(name);
        let file = read(&data[..], &Limits::default()).unwrap();
        let starts = frame_starts(&data, &file);
        let frames = split_all(&data, &file);
        let found: Vec<u64> = frames.iter().map(|f| f.0).collect();
        assert_eq!(found, starts, "{name}");
        // Each job's bytes are its frame's, whole: the next frame's start, or the file's end.
        for (i, (at, bytes)) in frames.iter().enumerate() {
            let end = starts.get(i + 1).map_or(data.len(), |&s| s as usize);
            assert_eq!(bytes[..], data[*at as usize..end], "{name}, frame {i}");
        }
    }
}

#[test]
fn a_frame_header_inside_a_frame_doesnt_end_it() {
    // A frame header's CRC-8 can match by chance inside a frame; the CRC-16 of the bytes before
    // it won't, so the frame runs on to the next real one.
    let data = test_file("level-8.flac");
    let file = read(&data[..], &Limits::default()).unwrap();
    let starts = frame_starts(&data, &file);
    let (first, second, third) = (starts[0] as usize, starts[1] as usize, starts[2] as usize);
    let mut frames = data[first..third].to_vec();
    let a = second - first;
    let inside = a / 2;
    frames.copy_within(a..a + 16, inside);
    let crc = crc16(&frames[..a - 2]).to_be_bytes();
    frames[a - 2..a].copy_from_slice(&crc);
    assert!(parse_header(&frames[inside..]).is_ok());
    let header = parse_header(&frames).unwrap().len;
    assert_eq!(frame_end(&frames, header, false), Some(a));
}

/// A frame decoded ahead, with `took` bytes.
fn frame(took: usize) -> Frame {
    Frame {
        sample_rate: 44_100,
        bits_per_sample: 16,
        channels: 1,
        len: 2,
        samples: vec![took as i32, 0],
        took,
    }
}

#[test]
fn the_calling_thread_takes_a_frame_only_where_it_is() {
    let spare = Spare::default();
    let jobs: Vec<Result<Done, Error>> = vec![
        Ok(vec![(10, Some(frame(10))), (20, None)].into_iter()),
        Ok(vec![(30, Some(frame(30)))].into_iter()),
        Err(Error::Thread),
        Ok(vec![(50, Some(frame(50)))].into_iter()),
    ];
    let mut taken = Taken {
        results: jobs.into_iter(),
        job: Vec::new().into_iter(),
        current: None,
        spare: &spare,
        done: false,
    };
    assert!(taken.frame(5).is_none(), "before the first");
    assert_eq!(
        taken.frame(10).map(|(b, len)| (b.samples[0], len)),
        Some((10, 10))
    );
    assert!(taken.frame(20).is_none(), "a worker couldn't decode it");
    assert!(taken.frame(25).is_none(), "between frames");
    assert_eq!(taken.frame(30).map(|(_, len)| len), Some(30));
    // A thread failed: from there on, the calling thread decodes everything itself.
    assert!(taken.frame(50).is_none());
    assert!(taken.done);
    // The frames passed went back for reuse.
    assert_eq!(spare.samples.lock().unwrap().len(), 2);
}
