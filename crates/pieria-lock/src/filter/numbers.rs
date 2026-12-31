//! The numbers of the system calls the filter looks at, from the kernel's interface headers
//! (`asm/unistd_64.h` and `asm-generic/unistd.h`), which never change once given out.

use super::Calls;

/// x86-64, whose table has gaps where newer calls start at 424.
pub(crate) const X86_64: Calls = Calls {
    arch: 0xC000_003E,
    clone: 56,
    ioctl: 16,
    prlimit: 302,
    thread_kill: 200,
    to_self: &[
        62,  // kill
        234, // tgkill
        297, // rt_tgsigqueueinfo
    ],
    sockets: &[
        41,  // socket
        53,  // socketpair
        42,  // connect
        43,  // accept
        288, // accept4
        49,  // bind
        50,  // listen
        44,  // sendto
        46,  // sendmsg
        307, // sendmmsg
        47,  // recvmsg
        299, // recvmmsg
    ],
    cuda: [41, 42, 49, 50],
    refused: &[
        // Starting a program or a process (`clone` is looked into).
        59,  // execve
        322, // execveat
        57,  // fork
        58,  // vfork
        // Reaching into other processes, or signalling them (`kill` and the like are looked into).
        101, // ptrace
        310, // process_vm_readv
        311, // process_vm_writev
        434, // pidfd_open
        438, // pidfd_getfd
        424, // pidfd_send_signal
        440, // process_madvise
        448, // process_mrelease
        129, // rt_sigqueueinfo
        // Sharing memory and messages with them.
        29,  // shmget
        30,  // shmat
        31,  // shmctl
        64,  // semget
        65,  // semop
        220, // semtimedop
        66,  // semctl
        68,  // msgget
        69,  // msgsnd
        70,  // msgrcv
        71,  // msgctl
        240, // mq_open
        241, // mq_unlink
        242, // mq_timedsend
        243, // mq_timedreceive
        244, // mq_notify
        245, // mq_getsetattr
        // What files are to others, which Landlock leaves alone: their modes, owners, times and attributes.
        90,  // chmod
        91,  // fchmod
        268, // fchmodat
        452, // fchmodat2
        92,  // chown
        93,  // fchown
        94,  // lchown
        260, // fchownat
        132, // utime
        235, // utimes
        261, // futimesat
        280, // utimensat
        188, // setxattr
        189, // lsetxattr
        190, // fsetxattr
        197, // removexattr
        198, // lremovexattr
        199, // fremovexattr
        // Mounts and namespaces.
        165, // mount
        166, // umount2
        155, // pivot_root
        161, // chroot
        272, // unshare
        308, // setns
        428, // open_tree
        429, // move_mount
        430, // fsopen
        431, // fsconfig
        432, // fsmount
        433, // fspick
        442, // mount_setattr
        457, // statmount
        458, // listmount
        // The kernel's own programs, events, keys, modules and settings.
        321, // bpf
        298, // perf_event_open
        323, // userfaultfd
        248, // add_key
        249, // request_key
        250, // keyctl
        174, // create_module
        175, // init_module
        313, // finit_module
        176, // delete_module
        246, // kexec_load
        320, // kexec_file_load
        169, // reboot
        163, // acct
        167, // swapon
        168, // swapoff
        179, // quotactl
        443, // quotactl_fd
        103, // syslog
        153, // vhangup
        164, // settimeofday
        227, // clock_settime
        159, // adjtimex
        305, // clock_adjtime
        170, // sethostname
        171, // setdomainname
        172, // iopl
        173, // ioperm
        154, // modify_ldt
        134, // uselib
        139, // sysfs
        156, // _sysctl
        180, // nfsservctl
        212, // lookup_dcookie
        304, // open_by_handle_at
        300, // fanotify_init
        301, // fanotify_mark
        460, // lsm_set_self_attr
    ],
    absent: &[
        425, // io_uring_setup
        426, // io_uring_enter
        427, // io_uring_register
        435, // clone3
    ],
    socket: 41,
    close_range: 436,
    seccomp: 317,
    landlock_create: 444,
    landlock_add: 445,
    landlock_restrict: 446,
};

/// aarch64, by the kernel's generic table.
pub(crate) const AARCH64: Calls = Calls {
    arch: 0xC000_00B7,
    clone: 220,
    ioctl: 29,
    prlimit: 261,
    thread_kill: 130,
    to_self: &[
        129, // kill
        131, // tgkill
        240, // rt_tgsigqueueinfo
    ],
    sockets: &[
        198, // socket
        199, // socketpair
        203, // connect
        202, // accept
        242, // accept4
        200, // bind
        201, // listen
        206, // sendto
        211, // sendmsg
        269, // sendmmsg
        212, // recvmsg
        243, // recvmmsg
    ],
    cuda: [198, 203, 200, 201],
    refused: &[
        // Starting a program or a process (`clone` is looked into).
        221, // execve
        281, // execveat
        // Reaching into other processes, or signalling them (`kill` and the like are looked into).
        117, // ptrace
        270, // process_vm_readv
        271, // process_vm_writev
        434, // pidfd_open
        438, // pidfd_getfd
        424, // pidfd_send_signal
        440, // process_madvise
        448, // process_mrelease
        138, // rt_sigqueueinfo
        // Sharing memory and messages with them.
        194, // shmget
        196, // shmat
        195, // shmctl
        190, // semget
        193, // semop
        192, // semtimedop
        191, // semctl
        186, // msgget
        189, // msgsnd
        188, // msgrcv
        187, // msgctl
        180, // mq_open
        181, // mq_unlink
        182, // mq_timedsend
        183, // mq_timedreceive
        184, // mq_notify
        185, // mq_getsetattr
        // What files are to others, which Landlock leaves alone: their modes, owners, times and attributes.
        52,  // fchmod
        53,  // fchmodat
        452, // fchmodat2
        55,  // fchown
        54,  // fchownat
        88,  // utimensat
        5,   // setxattr
        6,   // lsetxattr
        7,   // fsetxattr
        14,  // removexattr
        15,  // lremovexattr
        16,  // fremovexattr
        // Mounts and namespaces.
        40,  // mount
        39,  // umount2
        41,  // pivot_root
        51,  // chroot
        97,  // unshare
        268, // setns
        428, // open_tree
        429, // move_mount
        430, // fsopen
        431, // fsconfig
        432, // fsmount
        433, // fspick
        442, // mount_setattr
        457, // statmount
        458, // listmount
        // The kernel's own programs, events, keys, modules and settings.
        280, // bpf
        241, // perf_event_open
        282, // userfaultfd
        217, // add_key
        218, // request_key
        219, // keyctl
        105, // init_module
        273, // finit_module
        106, // delete_module
        104, // kexec_load
        294, // kexec_file_load
        142, // reboot
        89,  // acct
        224, // swapon
        225, // swapoff
        60,  // quotactl
        443, // quotactl_fd
        116, // syslog
        58,  // vhangup
        170, // settimeofday
        112, // clock_settime
        171, // adjtimex
        266, // clock_adjtime
        161, // sethostname
        162, // setdomainname
        42,  // nfsservctl
        18,  // lookup_dcookie
        265, // open_by_handle_at
        262, // fanotify_init
        263, // fanotify_mark
        460, // lsm_set_self_attr
    ],
    absent: &[
        425, // io_uring_setup
        426, // io_uring_enter
        427, // io_uring_register
        435, // clone3
    ],
    socket: 198,
    close_range: 436,
    seccomp: 277,
    landlock_create: 444,
    landlock_add: 445,
    landlock_restrict: 446,
};
