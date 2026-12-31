//! The filter's verdicts, on both processors' numbers, from a small interpreter of the
//! instructions it uses.

use super::*;

const PROCESS: u32 = 4321;

/// What `program` answers for a call: 0 for allowed, or the error number.
fn verdict(program: &[Instruction], arch: u32, number: u32, arguments: [u64; 2]) -> u32 {
    let mut data = [0u8; 64];
    data[..4].copy_from_slice(&number.to_le_bytes());
    data[4..8].copy_from_slice(&arch.to_le_bytes());
    data[16..24].copy_from_slice(&arguments[0].to_le_bytes());
    data[24..32].copy_from_slice(&arguments[1].to_le_bytes());
    let (mut at, mut held) = (0, 0);
    loop {
        let i = program[at];
        at += 1;
        let holds = match i.code {
            LOAD => {
                let from = i.value as usize;
                held = u32::from_le_bytes(data[from..from + 4].try_into().unwrap());
                continue;
            }
            ANSWER if i.value == ALLOW => return 0,
            ANSWER => {
                assert_eq!(
                    i.value & 0xFFFF_0000,
                    REFUSE,
                    "an answer that isn't an error"
                );
                return i.value & 0xFFFF;
            }
            IF_EQUAL => held == i.value,
            IF_AT_LEAST => held >= i.value,
            IF_ANY_BIT => held & i.value != 0,
            other => panic!("instruction {other:#x}"),
        };
        at += usize::from(if holds { i.holds } else { i.fails });
    }
}

const BOTH: [Calls; 2] = [numbers::X86_64, numbers::AARCH64];

fn each(check: impl Fn(&Calls, &dyn Fn(u32, [u64; 2]) -> u32)) {
    for calls in BOTH {
        let program = program(&calls, PROCESS, false);
        check(&calls, &|number, arguments| {
            verdict(&program, calls.arch, number, arguments)
        });
    }
}

#[test]
fn every_listed_call_is_refused_with_its_error() {
    each(|calls, ask| {
        for (list, error) in [
            (calls.refused, EPERM),
            (calls.sockets, EACCES),
            (calls.absent, ENOSYS),
        ] {
            for &number in list {
                // Whatever its arguments: a Unix socket's kind is 1, the internet's 2 and 10.
                for first in [0, 1, 2, 10, u64::from(PROCESS), u64::MAX] {
                    assert_eq!(ask(number, [first, 0]), error, "call {number}");
                }
            }
        }
    });
}

#[test]
fn the_calls_a_job_lives_on_are_allowed() {
    // read, write, openat, close, mmap, munmap, futex, exit_group, getrandom, sched_getaffinity,
    // renameat (renameat2 on aarch64), unlinkat, and what the lock itself is taken with.
    let x86 = [
        0, 1, 257, 3, 9, 11, 202, 231, 318, 204, 82, 87, 444, 445, 446, 317,
    ];
    let arm = [
        63, 64, 56, 57, 222, 215, 98, 94, 278, 123, 38, 35, 444, 445, 446, 277,
    ];
    for (calls, numbers) in BOTH.iter().zip([x86, arm]) {
        let program = program(calls, PROCESS, false);
        for number in numbers {
            assert_eq!(
                verdict(&program, calls.arch, number, [0, 0]),
                0,
                "call {number}"
            );
        }
    }
}

#[test]
fn what_isnt_listed_passes() {
    each(|calls, ask| {
        let listed: Vec<u32> = answers(calls, false).iter().map(|(n, _)| *n).collect();
        for number in (0..NEWER).filter(|n| !listed.contains(n)) {
            assert_eq!(ask(number, [0, 0]), 0, "call {number}");
        }
    });
}

#[test]
fn a_call_is_found_by_halves() {
    let depth = |runs: usize| runs.ilog2() + 1;
    for (n, cuda) in [(0, false), (0, true), (1, false), (1, true)] {
        let calls = &BOTH[n];
        let runs = runs(answers(calls, cuda));
        assert!(runs.is_sorted_by(|a, b| a.0 < b.0));
        assert!(depth(runs.len()) <= 8, "{} runs", runs.len());
        // No jump is as long as the longest there is, which stands for one too long.
        let program = program(calls, PROCESS, cuda);
        assert!(
            program
                .iter()
                .all(|i| i.holds < u8::MAX && i.fails < u8::MAX)
        );
    }
}

#[test]
fn threads_start_and_processes_dont() {
    each(|calls, ask| {
        // What glibc starts a thread with, and what `fork` asks for: a signal at its end.
        assert_eq!(ask(calls.clone, [0x3D_0F00, 0]), 0);
        assert_eq!(ask(calls.clone, [0x0120_0011, 0]), EPERM);
        // `vfork`'s flags, and a new namespace's.
        assert_eq!(ask(calls.clone, [0x4111, 0]), EPERM);
        assert_eq!(ask(calls.clone, [0x1000_0011, 0]), EPERM);
    });
}

#[test]
fn signals_and_bounds_are_for_this_process_alone() {
    each(|calls, ask| {
        for &number in calls.to_self {
            assert_eq!(ask(number, [u64::from(PROCESS), 6]), 0);
            for other in [0, 1, u64::from(PROCESS) + 1, u64::MAX] {
                assert_eq!(ask(number, [other, 9]), EPERM);
            }
        }
        assert_eq!(ask(calls.prlimit, [0, 7]), 0);
        assert_eq!(ask(calls.prlimit, [u64::from(PROCESS), 7]), 0);
        assert_eq!(ask(calls.prlimit, [1, 7]), EPERM);
    });
}

#[test]
fn a_terminal_isnt_typed_into() {
    each(|calls, ask| {
        assert_eq!(ask(calls.ioctl, [0, 0x5412]), EPERM);
        // The kernel takes the low half of the request alone.
        assert_eq!(ask(calls.ioctl, [0, 0xFFFF_FFFF_0000_5412]), EPERM);
        assert_eq!(ask(calls.ioctl, [0, 0x541C]), EPERM);
        // A graphics device's request, and the size of a terminal.
        assert_eq!(ask(calls.ioctl, [5, 0xC010_6440]), 0);
        assert_eq!(ask(calls.ioctl, [1, 0x5413]), 0);
    });
}

#[test]
fn other_tables_of_calls_are_refused() {
    let [x86, arm] = &BOTH;
    let program = program(x86, PROCESS, false);
    // 32-bit x86's own convention, where 1 is exit and 11 execve, and the other processor's.
    for arch in [0x4000_0003, arm.arch] {
        for number in [0, 1, 11, 63] {
            assert_eq!(verdict(&program, arch, number, [0, 0]), EPERM);
        }
    }
    // x32's numbers: read, and its own execve.
    for number in [0x4000_0000, 0x4000_0000 + 520] {
        assert_eq!(verdict(&program, x86.arch, number, [0, 0]), ENOSYS);
    }
}

#[test]
fn a_call_newer_than_the_list_isnt_there() {
    each(|_, ask| {
        assert_eq!(ask(NEWER - 1, [0, 0]), 0);
        for number in [NEWER, NEWER + 10, 5000, u32::MAX] {
            assert_eq!(ask(number, [0, 0]), ENOSYS);
        }
    });
}

#[test]
fn no_call_is_listed_twice() {
    for calls in BOTH {
        let one = [calls.clone, calls.ioctl, calls.prlimit, calls.thread_kill];
        let mut all = [
            calls.refused,
            calls.sockets,
            calls.absent,
            calls.to_self,
            &one,
        ]
        .concat();
        let listed = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), listed);
        assert!(all.iter().all(|&n| n < NEWER));
    }
}

#[test]
fn cuda_gets_a_socket_that_reaches_nobody() {
    for calls in BOTH {
        let (with, without) = (
            program(&calls, PROCESS, true),
            program(&calls, PROCESS, false),
        );
        let ask = |number, arguments| verdict(&with, calls.arch, number, arguments);
        let [socket, connect, bind, listen] = calls.cuda;
        assert_eq!(i64::from(socket), calls.socket);
        for kind in [5, 0x8_0005] {
            assert_eq!(ask(socket, [1, kind]), 0);
            // The internet's, Netlink's, Bluetooth's and the virtual machine's.
            for family in [0, 2, 10, 16, 17, 31, 40, 0xFFFF_FFFF] {
                assert_eq!(ask(socket, [family, kind]), EACCES);
            }
        }
        for kind in [0, 1, 2, 3, 0x8_0001, 0x8_0002, 0x805] {
            assert_eq!(ask(socket, [1, kind]), EACCES);
        }
        assert_eq!(ask(connect, [9, 0]), ENOENT);
        assert_eq!([ask(bind, [9, 0]), ask(listen, [9, 0])], [0, 0]);
        // All else is answered as without it: taking a connection and sending among it.
        for number in (0..NEWER).filter(|n| !calls.cuda.contains(n)) {
            for first in [0, 1, u64::from(PROCESS)] {
                let plain = verdict(&without, calls.arch, number, [first, 0]);
                assert_eq!(ask(number, [first, 0]), plain, "call {number}");
            }
        }
    }
}
