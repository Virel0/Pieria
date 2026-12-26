//! A function table that stands in for libva and a driver in tests. It keeps what it was asked to
//! make, writes every call down in order, and notes each that breaks a rule: what `va.h` asks of
//! its caller, and what a driver was seen to need (`docs/observations/vaapi-surfaces.md`).

mod table;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::Display;
use super::load::Libraries;
use crate::ffi::{Id, Status};

/// `VA_STATUS_ERROR_OPERATION_FAILED`, which says nothing about whether a job is over.
pub(crate) const FAILED: Status = 1;

/// A job submitted: the surface it writes and what it uses.
#[derive(Clone)]
struct Job {
    surface: Id,
    context: Id,
    buffers: Vec<Id>,
    reads: Vec<Id>,
}

/// A context: its config, and every surface it was made for or used since.
struct Context {
    config: Id,
    used: BTreeSet<Id>,
}

#[derive(Default)]
struct State {
    last: Id,
    configs: BTreeSet<Id>,
    contexts: BTreeMap<Id, Context>,
    surfaces: BTreeSet<Id>,
    /// Each buffer's context, kind and bytes.
    buffers: BTreeMap<Id, (Id, i32, Vec<u8>)>,
    /// The picture begun on each context and not ended.
    begun: BTreeMap<Id, Job>,
    /// The jobs submitted that no wait has said are over.
    jobs: Vec<Job>,
    /// The context of the last job on each surface.
    wrote: BTreeMap<Id, Id>,
    /// The contexts whose jobs are being waited for.
    waited: Vec<Id>,
    terminated: bool,
    /// What waiting for a surface answers, where it isn't success.
    answers: BTreeMap<Id, Status>,
    /// The call that fails, and after how many of it.
    fails: Option<(&'static str, usize)>,
    /// The chroma siting and range each processing job asked for.
    colours: Vec<(u8, u8)>,
    calls: Vec<(&'static str, Id)>,
    broken: Vec<String>,
}

/// What a test has happen inside a call.
type Hook = (&'static str, Box<dyn FnOnce() + Send>);

/// The driver's state behind a display, for as long as the process.
#[derive(Default)]
pub(crate) struct Fake {
    state: Mutex<State>,
    hooks: Mutex<Vec<Hook>>,
}

impl State {
    fn id(&mut self) -> Id {
        self.last += 1;
        self.last
    }

    fn breaks(&mut self, rule: bool, what: impl Into<String>) {
        if rule {
            self.broken.push(what.into());
        }
    }

    /// Writes a call down; whether it's the one to fail.
    fn call(&mut self, name: &'static str, id: Id) -> bool {
        self.breaks(self.terminated, format!("{name} after vaTerminate"));
        self.calls.push((name, id));
        match &mut self.fails {
            Some((failing, 0)) if *failing == name => {
                self.fails = None;
                true
            }
            Some((failing, left)) if *failing == name => {
                *left -= 1;
                false
            }
            _ => false,
        }
    }
}

impl Fake {
    /// A driver, and a display on it, whose IDs no other's are.
    pub(crate) fn open() -> (&'static Self, Display) {
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let fake: &'static Self = Box::leak(Box::default());
        fake.state().last = OPENED.fetch_add(1, Ordering::Relaxed) << 16;
        let display = Display {
            f: table::FUNCTIONS,
            handle: ptr::from_ref(fake).cast_mut().cast(),
            version: (1, 0),
            node_name: String::new(),
            _node: File::open("/dev/null").unwrap(),
            _libraries: Libraries::none(),
        };
        (fake, display)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Has every wait for `surface` answer `status`.
    pub(crate) fn answer(&self, surface: Id, status: Status) {
        self.state().answers.insert(surface, status);
    }

    /// Has the call `name` fail once, after `count` of it that don't.
    pub(crate) fn fail(&self, name: &'static str, count: usize) {
        self.state().fails = Some((name, count));
    }

    /// Has `then` happen inside the next call `name`, on the thread that makes it.
    pub(crate) fn during(&self, name: &'static str, then: impl FnOnce() + Send + 'static) {
        self.hooks.lock().unwrap().push((name, Box::new(then)));
    }

    fn hook(&self, name: &'static str) {
        let hook = {
            let mut hooks = self.hooks.lock().unwrap();
            let at = hooks.iter().position(|h| h.0 == name);
            at.map(|at| hooks.remove(at).1)
        };
        if let Some(hook) = hook {
            hook();
        }
    }

    /// The rules broken so far.
    pub(crate) fn broken(&self) -> Vec<String> {
        self.state().broken.clone()
    }

    /// Where in the order of calls `name` was made.
    pub(crate) fn when(&self, name: &str) -> Vec<usize> {
        let state = self.state();
        let calls = state.calls.iter().enumerate();
        calls.filter(|(_, c)| c.0 == name).map(|(n, _)| n).collect()
    }

    /// The surfaces waited for, in order.
    pub(crate) fn synced(&self) -> Vec<Id> {
        let state = self.state();
        let calls = state.calls.iter();
        calls
            .filter(|c| c.0 == "sync surface")
            .map(|c| c.1)
            .collect()
    }

    /// How many contexts, surfaces and buffers there are.
    pub(crate) fn left(&self) -> [usize; 3] {
        let s = self.state();
        [s.contexts.len(), s.surfaces.len(), s.buffers.len()]
    }

    pub(crate) fn colours(&self) -> Vec<(u8, u8)> {
        self.state().colours.clone()
    }

    /// Checks that no rule was broken, and that nothing is left, the display neither.
    pub(crate) fn assert_over(&self) {
        assert_eq!(self.broken(), Vec::<String>::new());
        assert_eq!(self.left(), [0; 3]);
        assert!(self.state().terminated, "the display is still open");
    }
}
