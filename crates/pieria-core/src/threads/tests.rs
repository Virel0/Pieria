use super::{Threads, Times, cores, runnable};

/// `/proc/stat`'s shape on a machine of four processors: the total line, one line each, and
/// lines that aren't about processors.
fn stat(user: u64, idle: u64, iowait: u64) -> String {
    format!(
        "cpu  {user} 3 20 {idle} {iowait} 0 1 0 50 7\n\
         cpu0 1 0 0 1 0 0 0 0 0 0\ncpu1 1 0 0 1 0 0 0 0 0 0\n\
         cpu2 1 0 0 1 0 0 0 0 0 0\ncpu3 1 0 0 1 0 0 0 0 0 0\n\
         intr 12345 0 0\nctxt 999\nbtime 1700000000\nprocesses 4242\nprocs_running 2\n"
    )
}

#[test]
fn reads_the_processors_and_their_time_leaving_guest_time_out() {
    let times = Times::parse(&stat(100, 1000, 30)).unwrap();
    // user + nice + system + idle + iowait + irq + softirq + steal; guest's 50 and 7 are in
    // user and nice already.
    assert_eq!(times.total, 100 + 3 + 20 + 1000 + 30 + 1);
    assert_eq!(times.idle, 1030);
    assert_eq!(times.processors, 4);
}

#[test]
fn refuses_text_that_isnt_a_processor_report() {
    for text in [
        "",
        "intr 1 2 3\ncpu0 1 2 3 4 5 6 7 8\n",
        "cpu  1 2 3 4 5 6 7\ncpu0 1 2 3 4 5 6 7 8\n",
        "cpu  1 2 3 x 5 6 7 8\ncpu0 1 2 3 4 5 6 7 8\n",
        "cpu  1 2 3 4 5 6 7 8\nintr 1\n",
        "cpu  18446744073709551615 1 0 0 0 0 0 0\ncpu0 1 0 0 0 0 0 0 0\n",
    ] {
        assert_eq!(Times::parse(text), None, "{text:?}");
    }
}

#[test]
fn counts_the_processors_left_idle_to_the_nearest_whole_one() {
    let at = |busy: u64, idle: u64| Times {
        processors: 16,
        total: 1_000_000 + busy + idle,
        idle: 500_000 + idle,
    };
    let start = at(0, 0);
    // Idle throughout: every processor is free.
    assert_eq!(at(1, 79).free_since(&start), Some(16));
    // 10.3 processors busy of 16, as an encode on all cores was measured: 5.7 free.
    assert_eq!(at(103, 57).free_since(&start), Some(6));
    // Every processor busy.
    assert_eq!(at(80, 0).free_since(&start), Some(0));
    assert_eq!(at(79, 1).free_since(&start), Some(0));
}

#[test]
fn says_nothing_when_no_time_passed_or_the_counts_went_back() {
    let start = Times {
        processors: 16,
        total: 1000,
        idle: 500,
    };
    assert_eq!(start.free_since(&start), None);
    let back = Times {
        total: 900,
        ..start
    };
    assert_eq!(back.free_since(&start), None);
    let idle_back = Times {
        total: 1100,
        idle: 400,
        ..start
    };
    assert_eq!(idle_back.free_since(&start), None);
}

#[test]
fn free_gives_between_one_and_what_the_process_may_use() {
    let offered = std::thread::available_parallelism().map_or(1, usize::from);
    let free = Threads::free().get();
    assert!((1..=offered).contains(&free), "{free} of {offered}");
    if std::fs::read_to_string(super::PROC_STAT).is_err() {
        assert_eq!(free, offered.min(Threads::DEFAULT_MAX));
    }
}

#[test]
fn the_default_stays_at_most_four() {
    let offered = std::thread::available_parallelism().map_or(1, usize::from);
    assert_eq!(Threads::default().get(), offered.min(Threads::DEFAULT_MAX));
}

#[test]
fn reads_how_many_threads_are_runnable() {
    assert_eq!(runnable("0.20 0.18 0.12 1/80 11206\n"), Some(1));
    assert_eq!(runnable("12.33 7.13 5.19 17/2310 99\n"), Some(17));
    for text in [
        "",
        "0.20 0.18 0.12",
        "0.20 0.18 0.12 1 11206",
        "0.20 0.18 0.12 x/80 1",
    ] {
        assert_eq!(runnable(text), None, "{text:?}");
    }
}

#[test]
fn counts_cores_where_the_system_describes_them() {
    match cores() {
        Some(cores) => {
            let processors = std::fs::read_dir(super::SYS_CPUS)
                .unwrap()
                .filter(|e| {
                    let name = e.as_ref().unwrap().file_name();
                    let name = name.to_str().unwrap();
                    name.starts_with("cpu") && name[3..].parse::<u32>().is_ok()
                })
                .count();
            assert!((1..=processors).contains(&cores), "{cores} of {processors}");
        }
        None => assert!(std::fs::read_dir(super::SYS_CPUS).is_err()),
    }
}
