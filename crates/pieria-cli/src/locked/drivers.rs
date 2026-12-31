//! What the graphics drivers read and the devices they open, for the jobs that load one: the looser
//! lock (`docs/decisions/locked-in.md`). Still no network, no programs, and nothing written but the
//! devices.

use std::path::{Path, PathBuf};

use pieria_lock::Files;

/// Where the loaders and drivers look: shared libraries, then what lists and describes them, then
/// their settings.
const READ: [&str; 23] = [
    "/usr/lib",
    "/usr/lib64",
    "/usr/local/lib",
    "/lib",
    "/lib64",
    "/etc/ld.so.cache",
    // The Vulkan loader's drivers and settings.
    "/usr/share/vulkan",
    "/usr/local/share/vulkan",
    "/etc/vulkan",
    // Mesa's settings for each program, and its names for AMD's GPUs.
    "/usr/share/drirc.d",
    "/etc/drirc",
    "/usr/share/libdrm",
    // libva's, and NVIDIA's profiles.
    "/etc/libva.conf",
    "/usr/share/nvidia",
    "/etc/nvidia",
    // The EGL drivers there are, which NVIDIA's Vulkan driver loads its own through.
    "/etc/glvnd",
    "/usr/share/glvnd",
    // What GPUs the machine has.
    "/sys/bus/pci",
    "/sys/class/drm",
    "/sys/dev/char",
    "/sys/devices",
    "/sys/module",
    // What this process has mapped.
    "/proc/self",
];

/// What the kernel says of the machine and of NVIDIA's driver.
const MACHINE: [&str; 7] = [
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/devices",
    "/proc/modules",
    "/proc/version",
    "/proc/driver/nvidia",
    "/proc/sys/vm/mmap_min_addr",
];

/// The devices, beside NVIDIA's, whose names in `/dev` start with `nvidia`.
const DEVICES: [&str; 3] = ["/dev/dri", "/dev/null", "/dev/zero"];

/// Variables that name folders of libraries, separated by colons.
const FOLDERS: [&str; 2] = ["LD_LIBRARY_PATH", "LIBVA_DRIVERS_PATH"];

/// Variables that name the Vulkan loader's driver files, or folders of them.
const DRIVER_FILES: [&str; 3] = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"];

/// Adds them to `files`.
pub(super) fn allow(files: &mut Files) {
    files
        .read
        .extend(READ.iter().chain(&MACHINE).map(PathBuf::from));
    for name in FOLDERS.iter().chain(&DRIVER_FILES) {
        if let Some(paths) = std::env::var_os(name) {
            // An empty entry would stand for the working folder.
            let named = std::env::split_paths(&paths).filter(|p| p.is_absolute());
            files.read.extend(named);
        }
    }
    files.devices.extend(DEVICES.iter().map(PathBuf::from));
    let before = files.devices.len();
    files.devices.extend(nvidia());
    files.cuda = files.devices.len() > before;
}

/// NVIDIA's devices: its GPUs, and the ones it's controlled and shares memory through.
fn nvidia() -> impl Iterator<Item = PathBuf> {
    let listed = std::fs::read_dir("/dev").into_iter().flatten().flatten();
    listed
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"nvidia"))
        .map(|entry| Path::new("/dev").join(entry.file_name()))
}
