//! What a run does where a VA-API driver fails with pictures lent to its encoder.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::output::{Noted, Output};
use super::super::*;

/// Runs that lend where they may, if `lends`, write something if `writes`, and fail as `failures`
/// say in turn, working once those run out: whether each lent, and how it ended.
fn runs((lends, writes): (bool, bool), failures: Vec<Failure>) -> (Vec<bool>, Result<(), Failure>) {
    let (went, failures) = (RefCell::new(Vec::new()), RefCell::new(failures));
    let written = AtomicBool::new(false);
    let result = lent_or_copied(&written, |lending| {
        lending.set(lending.get() && lends);
        went.borrow_mut().push(lending.get());
        written.store(writes, Ordering::Relaxed);
        failures.borrow_mut().pop().map_or(Ok(()), Err)
    });
    (went.into_inner(), result)
}

fn driver() -> Failure {
    Failure::new(5, "vaSyncSurface failed").by_driver(true)
}

#[test]
fn a_driver_that_fails_before_anything_is_written_gets_its_pictures_copied() {
    let ran = runs((true, false), vec![driver()]);
    assert_eq!(ran, (vec![true, false], Ok(())));
}

#[test]
fn a_driver_that_fails_both_ways_is_status_4_while_nothing_is_written() {
    let ran = runs((true, false), vec![driver(), driver()]);
    let refused = Failure::new(4, "vaSyncSurface failed");
    assert_eq!(ran, (vec![true, false], Err(refused)));
}

#[test]
fn nothing_else_runs_twice() {
    let own = || Failure::new(5, "a segment that no picture falls in");
    let ran = runs((true, true), vec![driver()]);
    assert_eq!(ran, (vec![true], Err(driver())));
    let ran = runs((false, false), vec![driver()]);
    assert_eq!(ran, (vec![false], Err(driver())));
    let ran = runs((true, false), vec![own()]);
    assert_eq!(ran, (vec![true], Err(own())));
}

/// An output that fails every segment.
struct Failing;

impl Output for Failing {
    fn set_streams(&mut self, _: hls::VideoSetup, _: Option<audio::AudioSetup>) {}
    fn write(&mut self, _: &hls::Segment<'_>, _: &units::ParameterSets) -> Result<(), Failure> {
        Err(Failure::new(1, "full"))
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

#[test]
fn a_segment_that_fails_part_way_counts_as_written() {
    let written = AtomicBool::new(false);
    let mut output = Noted {
        output: Box::new(Failing),
        written: &written,
    };
    let segment = hls::Segment {
        number: 0,
        pictures: &[],
        end_ns: 0,
        audio: &[],
        ends: true,
    };
    let result = output.write(&segment, &units::ParameterSets::default());
    assert_eq!(result, Err(Failure::new(1, "full")));
    assert!(written.load(Ordering::Relaxed));
}
