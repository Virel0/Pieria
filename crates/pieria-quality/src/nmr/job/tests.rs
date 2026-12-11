use pieria_core::Limits;

use super::*;
use crate::nmr::tests::samples;

#[test]
fn a_worker_never_grows_past_what_was_counted() {
    let audio = Audio::new(2, 44_100, 0, &Limits::default()).unwrap();
    let r: Vec<u8> = samples(2 * 40_000, 0.4, 1)
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    let job = Job {
        inputs: [&r[..], &r[..]],
        audio,
        length: 40_000,
        model: Model::new(44_100),
    };
    let mut worker = Worker::new(&audio);
    let held = |w: &Worker| {
        let [a, b] = &w.samples;
        w.bytes.capacity() + 8 * (a.capacity() + b.capacity())
    };
    let counted = (super::super::WORKER_BYTES * 2) as usize;
    assert_eq!(held(&worker), counted);
    for i in 0..3 {
        job.block(&mut worker, i).unwrap();
        assert_eq!(held(&worker), counted, "block {i}");
    }
}
