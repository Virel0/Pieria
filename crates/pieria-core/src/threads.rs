//! How many threads a job may use, as the host chooses: `docs/decisions/threads.md`.

use std::num::NonZeroUsize;
use std::time::Duration;

/// How long [`Threads::free`] watches the processor. The kernel counts processor time in ticks,
/// usually 100 a second on each processor, so a longer watch measures finer: 50 ms gives each
/// processor 5 ticks, which places a machine's busy share within about one processor of 16,
/// while a threaded job, which runs for seconds, starts only 50 ms later.
const WATCH: Duration = Duration::from_millis(50);

/// Where Linux reports the processor time every processor has spent on each kind of work.
const PROC_STAT: &str = "/proc/stat";

/// Where Linux describes each processor, `cpuN`, with the processors that share its core in
/// `cpuN/topology/thread_siblings_list`.
const SYS_CPUS: &str = "/sys/devices/system/cpu";

/// Where Linux reports, among the load averages, how many threads are runnable now.
const PROC_LOADAVG: &str = "/proc/loadavg";

/// How many times [`Threads::free`] reads the runnable count, [`GLANCE_GAP`] apart, to tell an
/// idle machine: work that keeps processors busy shows in every read, while a thread that wakes
/// for a moment, as a system daemon does when a program starts, is gone from one of them.
const GLANCES: u32 = 3;

/// The time between two reads of the runnable count: short, so an idle machine's job starts
/// within about a millisecond.
const GLANCE_GAP: Duration = Duration::from_micros(100);

/// How many threads a job decodes on at once, 1 to [`Threads::MAX`]. With 1, no thread is
/// started and the job runs on the calling thread alone; with more, a reading thread is started
/// beside the decoding ones. Every count gives the same output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threads(NonZeroUsize);

impl Threads {
    /// The calling thread alone.
    pub const ONE: Self = Self(NonZeroUsize::MIN);

    /// The most threads a job may be given.
    pub const MAX: usize = 64;

    /// The most threads [`Threads::default`] gives, and [`Threads::free`] where it can't measure.
    pub const DEFAULT_MAX: usize = 4;

    /// `count` threads, taken as 1 if 0 and as [`Threads::MAX`] if more.
    pub fn new(count: usize) -> Self {
        NonZeroUsize::new(count.min(Self::MAX)).map_or(Self::ONE, Self)
    }

    /// How many.
    pub fn get(self) -> usize {
        self.0.get()
    }

    /// As many threads as the machine has processors free now, for a host that runs batch jobs
    /// and wants each to use what nothing else is using: every core when the machine is idle,
    /// fewer when other work keeps some busy, and at least 1. It counts cores, not the hardware
    /// threads that share one, where the system describes them, and never more processors than
    /// this process may run on (`std::thread::available_parallelism`, which follows its affinity
    /// and a container's quota).
    /// Where the system reports it (Linux's `/proc`), a machine where nothing but the caller is
    /// runnable is taken as idle at once; otherwise it watches the processor for 50 ms. Elsewhere
    /// it gives what [`Threads::default`] does. The count holds for the whole job, so work that
    /// starts later is left to the host's priorities (`docs/decisions/threads.md`).
    pub fn free() -> Self {
        let offered = cores().map_or(offered(), |cores| cores.min(offered()));
        if nothing_else_runnable() {
            return Self::new(offered);
        }
        match free_processors() {
            Some(free) => Self::new(free.clamp(1, offered)),
            None => Self::new(offered.min(Self::DEFAULT_MAX)),
        }
    }
}

impl Default for Threads {
    /// What the processor offers, at most [`Threads::DEFAULT_MAX`]: for a host such as an app
    /// whose playback and screen share the processor with its jobs. A batch host may want
    /// [`Threads::free`].
    fn default() -> Self {
        Self::new(offered().min(Self::DEFAULT_MAX))
    }
}

/// How many processors this process may run on.
fn offered() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

/// How many cores the machine's processors are on: the distinct lists of processors sharing a
/// core, or `None` where the system doesn't describe them.
fn cores() -> Option<usize> {
    let mut cores = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(SYS_CPUS).ok()? {
        let name = entry.ok()?.file_name();
        let is_processor = name
            .to_str()
            .and_then(|n| n.strip_prefix("cpu"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !is_processor {
            continue;
        }
        let path = std::path::Path::new(SYS_CPUS)
            .join(&name)
            .join("topology/thread_siblings_list");
        // An offline processor has no topology; it runs nothing anyway.
        if let Ok(siblings) = std::fs::read_to_string(path) {
            cores.insert(siblings.trim().to_owned());
        }
    }
    (!cores.is_empty()).then_some(cores.len())
}

/// Whether, in one of [`GLANCES`] reads at least, no thread but the caller was runnable, so the
/// watch can be skipped: `false` where the system doesn't say.
fn nothing_else_runnable() -> bool {
    let mut fewest = None;
    for glance in 0..GLANCES {
        if glance > 0 {
            std::thread::sleep(GLANCE_GAP);
        }
        let Some(count) = std::fs::read_to_string(PROC_LOADAVG)
            .ok()
            .and_then(|text| runnable(&text))
        else {
            return false;
        };
        fewest = Some(fewest.map_or(count, |fewest: u64| fewest.min(count)));
    }
    fewest.is_some_and(|fewest| fewest <= 1)
}

/// How many threads `/proc/loadavg`'s text says are runnable, the reading one included: the
/// number before the slash in its fourth field (`0.20 0.18 0.12 1/80 11206`).
fn runnable(text: &str) -> Option<u64> {
    let (count, _) = text.split_ascii_whitespace().nth(3)?.split_once('/')?;
    count.parse().ok()
}

/// How many of the machine's processors did no work over [`WATCH`], or `None` where the system
/// doesn't say.
fn free_processors() -> Option<usize> {
    let before = Times::parse(&std::fs::read_to_string(PROC_STAT).ok()?)?;
    std::thread::sleep(WATCH);
    let after = Times::parse(&std::fs::read_to_string(PROC_STAT).ok()?)?;
    after.free_since(&before)
}

/// The processor time `/proc/stat` reports, in ticks: what every processor together spent, and
/// how much of it idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Times {
    /// How many processors the machine has online.
    processors: usize,
    /// All the time they spent.
    total: u64,
    /// The time they spent idle, waiting for reads and writes included.
    idle: u64,
}

impl Times {
    /// Reads `/proc/stat`'s text: its first line, `cpu` and the ticks spent on user, nice,
    /// system, idle, iowait, irq, softirq and steal time (guest time, after them, is already
    /// counted in user and nice), and a `cpuN` line for each processor online.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let mut fields = lines.next()?.split_ascii_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        let ticks: Vec<u64> = fields
            .take(8)
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        let [user, nice, system, idle, iowait, irq, softirq, steal] = ticks.try_into().ok()?;
        let total = [user, nice, system, idle, iowait, irq, softirq, steal]
            .into_iter()
            .try_fold(0u64, u64::checked_add)?;
        let processors = lines
            .filter(|line| {
                line.strip_prefix("cpu")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            })
            .count();
        (processors > 0).then_some(Self {
            processors,
            total,
            idle: idle.checked_add(iowait)?,
        })
    }

    /// How many processors were free between `earlier` and these times, to the nearest whole
    /// one: the share of the time spent idle, of every processor. `None` if no time passed or
    /// the counts went back, as they do if processors go offline.
    fn free_since(&self, earlier: &Self) -> Option<usize> {
        let total = u128::from(self.total.checked_sub(earlier.total)?);
        let idle = u128::from(self.idle.checked_sub(earlier.idle)?);
        if total == 0 || idle > total {
            return None;
        }
        let processors = u128::try_from(self.processors).ok()?;
        // Rounded to the nearest: (2 * processors * idle + total) / (2 * total).
        let free = (2 * processors * idle + total) / (2 * total);
        usize::try_from(free).ok()
    }
}

#[cfg(test)]
mod tests;
