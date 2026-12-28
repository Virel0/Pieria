use super::*;

#[test]
fn a_thread_that_stops_midway_ends_the_others_work() {
    let flow = Flow::<u8>::new();
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| flow.work(|| false));
        let stops = scope.spawn(|| {
            let _watch = Watch(&flow);
            panic!("stopped by the test");
        });
        assert!(stops.join().is_err());
        waits.join().unwrap();
    });
    assert!(flow.failed());
}
