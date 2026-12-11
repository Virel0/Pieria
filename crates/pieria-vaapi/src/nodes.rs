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

/// The PCI address of the GPU behind the node `name`, from the link its sysfs entry keeps to its
/// device, where that is a PCI address.
fn pci_bus(name: &str) -> Option<String> {
    let link = std::fs::read_link(Path::new("/sys/class/drm").join(name).join("device")).ok()?;
    let address = link.file_name()?.to_str()?;
    let pci = address.len() == 12
        && address.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b':',
            10 => b == b'.',
            _ => b.is_ascii_hexdigit(),
        });
    pci.then(|| address.to_ascii_lowercase())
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
    fn stops_at_the_most_nodes() {
        let names = (0..100).map(|n| format!("renderD{}", 128 + n));
        let (numbers, cut) = numbered(names);
        assert_eq!(numbers.len(), MAX_NODES);
        assert!(cut);
    }
}
