use super::*;
use crate::frame::Segments;

/// A frame that doesn't give a map of segments says nothing about the one before it: a later frame
/// that reads the map still waits for the frame that is filling it in.
#[test]
fn only_the_frame_that_gives_a_map_of_segments_finishes_it() {
    let data = include_bytes!("../../tests/files/crafted-segments-1.ivf");
    let queue = Arc::new(Queue::default());
    let workers = Workers {
        queue: Arc::clone(&queue),
        most: 100,
    };
    let mut decoder = Decoder::on(&Limits::default(), workers);
    let (mut rest, mut given, mut not) = (&data[32..], 0, 0);
    while let Some((header, after)) = rest.split_first_chunk::<12>() {
        let size = u32::from_le_bytes(*header.first_chunk().unwrap()) as usize;
        decoder.push(&after[..size], &mut |_| Ok(())).unwrap();
        rest = &after[size..];
        // Its job done here, in order, but beside a map no row of which is there.
        let mut job = queue.waiting.lock().unwrap().jobs.pop_front().unwrap();
        let gives = job.h.segment_probs.is_some();
        if gives {
            given += 1;
        } else if job.h.adjust.segmented {
            // It would wait for that map.
            job.run();
            continue;
        } else {
            not += 1;
        }
        let map = Arc::new(Segments::new(job.frame.size.count(), 0));
        if !gives {
            job.segments = Arc::clone(&map);
        }
        let map = Arc::clone(&job.segments);
        job.run();
        assert_eq!(map.progress.done() > 0, gives);
    }
    assert!(given > 0 && not > 0);
}
