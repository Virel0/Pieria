//! The machine's DRM render nodes, which VA-API opens: `/dev/dri/renderD128` and up.

use std::path::{Path, PathBuf};

use crate::driver::NodeAnswer;

/// The most render nodes Pieria looks at; Linux numbers them from 128 to 191.
pub const MAX_NODES: usize = 64;

/// A render node: its name and path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Node {
    pub(crate) answer: NodeAnswer,
    pub(crate) path: PathBuf,
}

/// The render nodes in `/dev/dri`, by number, at most [`MAX_NODES`], and whether there were
/// more.
pub(crate) fn list() -> (Vec<Node>, bool) {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return (Vec::new(), false);
    };
    let names = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned));
    let (numbers, cut) = numbered(names);
    let nodes = numbers
        .into_iter()
        .map(|number| {
            let name = format!("renderD{number}");
            Node {
                path: Path::new("/dev/dri").join(&name),
                answer: NodeAnswer {
                    pci_bus: pci_bus(&name),
                    name,
                },
            }
        })
        .collect();
    (nodes, cut)
}

/// The numbers of the names that are render nodes (`renderD` and a number), in order, at most
/// [`MAX_NODES`], and whether there were more.
pub(crate) fn numbered(names: impl Iterator<Item = String>) -> (Vec<u32>, bool) {
    let mut numbers: Vec<u32> = Vec::new();
    let mut cut = false;
    for name in names {
        let Some(number) = name
            .strip_prefix("renderD")
            .filter(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse().ok())
        else {
            continue;
        };
        if numbers.len() == MAX_NODES {
            cut = true;
            continue;
        }
        numbers.push(number);
    }
    numbers.sort_unstable();
    numbers.dedup();
    (numbers, cut)
}

/// The PCI address of the GPU behind the node `name`: the node is looked up by its device number,
/// not its name, as a container may give a node another GPU's name (`--device` mapping one
/// render node onto another's path) while the host's sysfs keeps the real names.
fn pci_bus(name: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let rdev = std::fs::metadata(Path::new("/dev/dri").join(name))
        .ok()?
        .rdev();
    pci_bus_in(Path::new("/sys"), rdev)
}

/// The PCI address of the character device numbered `rdev`, from the link its entry under
/// `sys`'s `dev/char` keeps to its device, where that is a PCI address.
fn pci_bus_in(sys: &Path, rdev: u64) -> Option<String> {
    let (major, minor) = device_numbers(rdev);
    let entry = sys.join("dev/char").join(format!("{major}:{minor}"));
    let link = std::fs::read_link(entry.join("device")).ok()?;
    let address = link.file_name()?.to_str()?;
    let pci = address.len() == 12
        && address.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b':',
            10 => b == b'.',
            _ => b.is_ascii_hexdigit(),
        });
    pci.then(|| address.to_ascii_lowercase())
}

/// A device number's major and minor numbers (32 bits each), as Linux packs them: the minor's
/// low 8 bits, then the major's low 12, then the rest of the minor, then the rest of the major.
fn device_numbers(rdev: u64) -> (u64, u64) {
    let major = ((rdev >> 8) & 0xFFF) | ((rdev >> 32) & 0xFFFF_F000);
    let minor = (rdev & 0xFF) | ((rdev >> 12) & 0xFFFF_FF00);
    (major, minor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_render_nodes_in_number_order() {
        let names = [
            "card1",
            "renderD129",
            "by-path",
            "renderD128",
            "renderDx",
            "renderD",
        ];
        let (numbers, cut) = numbered(names.into_iter().map(str::to_owned));
        assert_eq!(numbers, [128, 129]);
        assert!(!cut);
    }

    #[test]
    fn device_numbers_unpack_as_linux_packs_them() {
        // renderD128 is 226:128 on Linux.
        assert_eq!(device_numbers((226 << 8) | 128), (226, 128));
        // Numbers past 12 and 8 bits keep their high parts higher up, as Linux packs them.
        let pack = |major: u64, minor: u64| {
            ((major & 0xFFF) << 8)
                | ((major & !0xFFF) << 32)
                | (minor & 0xFF)
                | ((minor & !0xFF) << 12)
        };
        for (major, minor) in [(226, 128), (0x1_2345, 0xA_BCDE), (4095, 255), (4096, 256)] {
            assert_eq!(device_numbers(pack(major, minor)), (major, minor));
        }
    }

    #[test]
    fn a_node_is_found_by_its_device_number_not_its_name() {
        let sys = std::env::temp_dir().join(format!("pieria-vaapi-sys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        // The host's sysfs: 226:129 is the GPU at 0e:00.0, which a container may have mapped
        // onto the path /dev/dri/renderD128; renderD128's own entry names another GPU.
        let by_number = sys.join("dev/char/226:129");
        let by_name = sys.join("class/drm/renderD128");
        for (dir, address) in [(&by_number, "0000:0e:00.0"), (&by_name, "0000:03:00.0")] {
            std::fs::create_dir_all(dir).unwrap();
            let target = format!("../../../devices/pci0000:00/{address}");
            std::os::unix::fs::symlink(target, dir.join("device")).unwrap();
        }
        let found = pci_bus_in(&sys, (226 << 8) | 129);
        assert_eq!(found.as_deref(), Some("0000:0e:00.0"));
        assert_eq!(pci_bus_in(&sys, (226 << 8) | 130), None);
        std::fs::remove_dir_all(sys).unwrap();
    }

    #[test]
    fn stops_at_the_most_nodes() {
        let names = (0..100).map(|n| format!("renderD{}", 128 + n));
        let (numbers, cut) = numbered(names);
        assert_eq!(numbers.len(), MAX_NODES);
        assert!(cut);
    }
}
