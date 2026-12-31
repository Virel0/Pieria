//! MPEG-4 Part 2 on the processor as the jobs take it.

use std::rc::Rc;

use super::*;
use crate::gpu_decode::hosted::Buffers;

/// A frame goes on in the buffer it was laid out in where whoever takes it takes buffers, and holds
/// the samples it holds where they are copied.
#[test]
fn frames_are_handed_over_and_not_copied() {
    let stream = std::fs::read(crates().join("pieria-mpeg4/tests/files/half-b.m4v")).unwrap();
    let limits = Limits::default();
    let frames = |buffers: Option<Rc<Buffers>>| {
        let mut frames = Vec::new();
        let mut rooms = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            let Some(buffers) = &buffers else {
                frames.push(f.data.to_vec());
                return Ok(());
            };
            assert!(f.data.is_empty());
            let room = Vec::with_capacity(1 << 20);
            rooms.push(room.as_ptr());
            let taken = buffers.take(f, room);
            // Each after the first lies in the room given for the one before it.
            let before = rooms.len().checked_sub(2).map(|i| rooms[i]);
            assert!(before.is_none_or(|room| room == taken.as_ptr()));
            frames.push(taken);
            Ok(())
        };
        pieria_mpeg4::decode_threaded(Threads::new(1), limits, |d| {
            let mut decoder = Decoder::Cpu(Box::new(CpuDecoder::new(d, &limits)));
            if let Some(buffers) = &buffers {
                decoder.set_buffers(Rc::clone(buffers));
            }
            let Decoder::Cpu(d) = &mut decoder else {
                return;
            };
            assert!(d.push(&stream, &mut sink).is_ok());
            assert!(d.finish(&mut sink).is_ok());
        })
        .unwrap();
        frames
    };
    let copied = frames(None);
    assert!(copied.len() > 2 && copied.iter().all(|f| !f.is_empty()));
    assert_eq!(frames(Some(Rc::new(Buffers::new(true)))), copied);
}
