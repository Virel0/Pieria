//! The frames to decode of test streams, for the decoder's tests.

use std::path::PathBuf;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::{Job, Stream};

/// Every frame to decode of the stream `name`, a path from this crate's folder without its
/// `.obu`.
pub(crate) fn jobs(name: &str) -> Vec<Job> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("{name}.obu"));
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    for unit in pieria_headers::av1::temporal_units(&data, &limits).unwrap() {
        stream.push(unit, &mut steps).unwrap();
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

/// Every frame to decode of `pieria-gpu`'s test stream `name`.
pub(crate) fn gpu_jobs(name: &str) -> Vec<Job> {
    jobs(&format!("../pieria-gpu/tests/files/{name}"))
}
