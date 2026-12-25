use std::cell::RefCell;
use std::rc::Rc;

use super::*;

/// What happened, in order.
type Log = Rc<RefCell<Vec<&'static str>>>;

/// A context whose destruction is logged.
struct Context(Log);

impl Drop for Context {
    fn drop(&mut self) {
        self.0.borrow_mut().push("destroyed");
    }
}

fn waited(log: &Log, done: bool) -> (bool, ()) {
    log.borrow_mut()
        .push(if done { "done" } else { "not done" });
    (done, ())
}

#[test]
fn a_context_outlives_the_session_until_its_job_is_done() {
    let log = Log::default();
    let session = Rc::new(Context(Rc::clone(&log)));
    let surface = Unfinished::new();
    surface.begin(Rc::clone(&session));
    drop(session);
    assert!(log.borrow().is_empty(), "a job still uses it");
    assert!(surface.any());
    surface.wait(|| waited(&log, true));
    assert_eq!(*log.borrow(), ["done", "destroyed"]);
    assert!(!surface.any());
}

#[test]
fn a_wait_that_fails_keeps_what_the_jobs_use() {
    let log = Log::default();
    let surface = Unfinished::new();
    surface.begin(Context(Rc::clone(&log)));
    surface.wait(|| waited(&log, false));
    assert!(surface.any());
    surface.wait(|| waited(&log, true));
    assert_eq!(*log.borrow(), ["not done", "done", "destroyed"]);
}

#[test]
fn nobody_is_waited_for_twice() {
    let surface = Unfinished::new();
    assert_eq!(surface.wait(|| (true, 1)), None);
    surface.begin(());
    assert_eq!(surface.wait(|| (true, 2)), Some(2));
    assert_eq!(surface.wait(|| (true, 3)), None);
}

#[test]
fn every_surface_with_a_job_left_holds_the_context() {
    let log = Log::default();
    let context = Rc::new(Context(Rc::clone(&log)));
    let surfaces = [Unfinished::new(), Unfinished::new()];
    for surface in &surfaces {
        surface.begin(Rc::clone(&context));
    }
    drop(context);
    for surface in &surfaces {
        surface.wait(|| waited(&log, true));
    }
    assert_eq!(*log.borrow(), ["done", "done", "destroyed"]);
}

#[test]
fn a_panic_while_waiting_lets_go_of_nothing() {
    let log = Log::default();
    let surface = Unfinished::new();
    surface.begin(Context(Rc::clone(&log)));
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        surface.wait(|| -> (bool, ()) { panic!("a test") });
    }));
    assert!(panicked.is_err() && surface.any() && log.borrow().is_empty());
    surface.wait(|| waited(&log, true));
    assert_eq!(*log.borrow(), ["done", "destroyed"]);
}

#[test]
fn nobody_waits_while_a_picture_is_submitted() {
    let surface = Unfinished::new();
    let claim = surface.claim();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| surface.wait(|| (true, ())));
        surface.begin(());
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!waiting.is_finished() && surface.any());
        drop(claim);
        waiting.join().unwrap();
    });
    assert!(!surface.any());
}

/// Lets go slowly, then says so.
struct Slow(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for Slow {
    fn drop(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// What letting go finds out is there for whoever asks next, on any thread.
#[test]
fn nobody_is_answered_while_a_job_is_let_go_of() {
    let gone = std::sync::Arc::default();
    let surface = Unfinished::new();
    surface.begin(Slow(std::sync::Arc::clone(&gone)));
    let (waited, waiting) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| surface.wait(|| (true, waited.send(()).unwrap())));
        waiting.recv().unwrap();
        assert_eq!(surface.wait(|| (true, ())), None);
        assert!(gone.load(std::sync::atomic::Ordering::SeqCst));
    });
}
