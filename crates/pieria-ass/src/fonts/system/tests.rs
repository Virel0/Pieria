use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use super::*;
use crate::fonts::tests::{folder, lato};
use crate::fonts::{FontSources, Fonts};

/// How long a search of a hostile folder may take: it reads a few megabytes at most.
const QUICK: Duration = Duration::from_secs(10);

fn searched(roots: &[&Path], bounds: Bounds) -> Folders {
    Folders::new(roots.iter().map(|r| r.to_path_buf()).collect(), bounds)
}

#[test]
fn indexes_faces_and_loads_each_one_once_when_picked() {
    let dir = folder("index");
    fs::create_dir_all(dir.join("a/b")).unwrap();
    let [regular, italic] = <[Vec<u8>; 2]>::try_from(lato()).unwrap();
    fs::write(dir.join("a/b/regular.ttf"), &regular).unwrap();
    fs::write(dir.join("a/italic"), &italic).unwrap();
    fs::write(dir.join("a/notes.txt"), b"not a font").unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert_eq!(folders.searched(), None, "nothing read before it's needed");
    assert_eq!(folders.indexed(), 2);
    assert!(
        folders
            .names()
            .iter()
            .all(|(_, n)| n.contains(&"lato".to_owned()))
    );
    let face = folders.family("lato", 400, true).unwrap();
    assert!(face.italic && face.tier == Tier::System);
    assert!(folders.family("lato", 400, true).is_none(), "loaded once");
    let regular = folders.family("lato", 700, false).unwrap();
    assert!(!regular.italic);
    assert!(folders.family("other", 400, false).is_none());
    assert!(
        folders.character('a', 400, false).is_empty(),
        "both faces were tried"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_huge_file_is_read_only_as_far_as_its_tables_are_wanted() {
    let dir = folder("huge");
    // Lato whose naming table claims to be 4 GB long, far into a sparse 6 GiB file, and a
    // 6 GiB file of zeros.
    let mut font = lato().remove(0);
    let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
    for t in 0..tables {
        let at = 12 + 16 * t;
        if &font[at..at + 4] == b"name" || &font[at..at + 4] == b"cmap" {
            font[at + 8..at + 12]
                .copy_from_slice(&0x1_0000_0000u64.saturating_sub(64).to_be_bytes()[4..]);
            font[at + 12..at + 16].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
        }
    }
    let huge = fs::File::create(dir.join("huge.ttf")).unwrap();
    std::io::Write::write_all(&mut &huge, &font).unwrap();
    huge.set_len(6 << 30).unwrap();
    fs::File::create(dir.join("zeros.ttf"))
        .unwrap()
        .set_len(6 << 30)
        .unwrap();
    let started = Instant::now();
    let mut folders = searched(&[&dir], Bounds::default());
    let indexed = folders.indexed();
    let read = folders.searched().unwrap();
    assert!(indexed <= 1);
    assert!(read < 1 << 20, "{read} bytes read");
    let mut fonts = Fonts::from_sources(FontSources {
        folders: vec![dir.clone()],
        bundled: true,
        ..FontSources::default()
    });
    fonts.prepare(&[("Lato", 400, false)], "aЖ".chars().map(|c| (c, 0)));
    assert!(started.elapsed() < QUICK, "{:?}", started.elapsed());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn many_files_and_deep_folders_stop_at_the_bounds() {
    let dir = folder("many");
    let regular = lato().remove(0);
    for n in 0..300 {
        let data: &[u8] = if n % 10 == 0 { &regular } else { b"junk" };
        fs::write(dir.join(format!("{n:03}")), data).unwrap();
    }
    let bounds = Bounds {
        entries: 400,
        files: 100,
        faces: 5,
        ..Bounds::default()
    };
    let found = walk::files(std::slice::from_ref(&dir), &bounds);
    assert!(found.len() <= 100);
    assert_eq!(searched(&[&dir], bounds).indexed(), 5);
    let entries = Bounds {
        entries: 150,
        ..Bounds::default()
    };
    assert!(
        walk::files(std::slice::from_ref(&dir), &entries).is_empty(),
        "a folder of more entries than allowed isn't taken"
    );
    assert_eq!(searched(&[&dir], Bounds::default()).indexed(), 30);
    // A font 20 folders down is past the depth walked.
    let mut deep = dir.join("deep");
    for n in 0..20 {
        deep = deep.join(format!("{n}"));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("font.ttf"), &regular).unwrap();
    let depth = Bounds {
        depth: 25,
        ..Bounds::default()
    };
    let deep_root = dir.join("deep");
    assert_eq!(searched(&[&deep_root], depth).indexed(), 1);
    assert_eq!(searched(&[&deep_root], Bounds::default()).indexed(), 0);
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn links_never_lead_out_of_the_folder_or_round_a_loop() {
    use std::os::unix::fs::symlink;
    let root = folder("links");
    let (fonts, outside) = (root.join("fonts"), root.join("outside"));
    fs::create_dir_all(&fonts).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let [regular, italic] = <[Vec<u8>; 2]>::try_from(lato()).unwrap();
    fs::write(fonts.join("a.ttf"), &regular).unwrap();
    fs::write(outside.join("b.ttf"), &italic).unwrap();
    symlink(&fonts, fonts.join("loop")).unwrap();
    symlink(&root, fonts.join("up")).unwrap();
    symlink(fonts.join("self"), fonts.join("self")).unwrap();
    symlink(fonts.join("a.ttf"), fonts.join("inside.ttf")).unwrap();
    symlink(outside.join("b.ttf"), fonts.join("out.ttf")).unwrap();
    let started = Instant::now();
    let found = walk::files(std::slice::from_ref(&fonts), &Bounds::default());
    assert_eq!(found, [fs::canonicalize(fonts.join("a.ttf")).unwrap()]);
    let mut folders = searched(&[&fonts], Bounds::default());
    assert_eq!(folders.indexed(), 1);
    let face = folders.family("lato", 400, true).unwrap();
    assert!(!face.italic, "the italic outside the folder isn't found");
    assert!(started.elapsed() < QUICK);
    // A link to a file inside the folder is taken.
    let linked = folder("links-inside");
    fs::create_dir_all(linked.join("real")).unwrap();
    fs::write(linked.join("real/c.ttf"), &italic).unwrap();
    symlink(linked.join("real/c.ttf"), linked.join("c.ttf")).unwrap();
    let real = fs::canonicalize(linked.join("real/c.ttf")).unwrap();
    assert_eq!(
        walk::files(std::slice::from_ref(&linked), &Bounds::default()),
        [real]
    );
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&linked).unwrap();
}

#[test]
fn truncated_and_broken_fonts_do_no_harm() {
    let dir = folder("broken");
    let regular = lato().remove(0);
    for cut in [
        0,
        4,
        12,
        30,
        200,
        2000,
        regular.len() / 2,
        regular.len() - 1,
    ] {
        fs::write(dir.join(format!("cut-{cut}.ttf")), &regular[..cut]).unwrap();
    }
    let mut flipped = regular.clone();
    for byte in flipped.iter_mut().skip(300).step_by(7) {
        *byte ^= 0x5A;
    }
    fs::write(dir.join("flipped.ttf"), &flipped).unwrap();
    // A face claiming 65,535 tables, every one at the font's start.
    let mut many = regular.clone();
    many[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    fs::write(dir.join("many.ttf"), &many).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    let _ = folders.indexed();
    for c in ['a', 'Ж', '\u{4E00}'] {
        let _ = folders.character(c, 400, false);
    }
    let _ = folders.family("lato", 400, false);
    // Drawn through a renderer, any face that loaded draws or is left out, without a panic.
    let script = "[Script Info]\nPlayResX: 64\nPlayResY: 36\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, Outline, Shadow, Alignment\nStyle: Default,Lato,20,1,1,2\n\n\
        [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Text Жж {\\i1}one\n";
    let limits = pieria_core::Limits::default();
    let subtitles = pieria_subs::read_file(script.as_bytes(), &limits).unwrap();
    let sources = FontSources {
        folders: vec![dir.clone()],
        bundled: true,
        ..FontSources::default()
    };
    let mut renderer = crate::Renderer::with_sources(&subtitles, sources, 64, 36, &limits).unwrap();
    for image in renderer.render(0).unwrap() {
        assert!(image.x >= 0 && image.x as u32 + image.width <= 64);
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// Makes a FIFO at `path` with the system's `mkfifo`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn fifo(path: &Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_font_replaced_by_a_fifo_is_left_out_without_waiting() {
    let dir = folder("fifo");
    let path = dir.join("lato.ttf");
    fs::write(&path, lato().remove(0)).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert_eq!(folders.indexed(), 1);
    // Swapped for a FIFO between indexing and loading: opening it must not wait for a writer.
    fs::remove_file(&path).unwrap();
    fifo(&path);
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(folders.family("lato", 400, false).is_some());
    });
    let loaded = got.recv_timeout(Duration::from_secs(3));
    // Lets a blocked opener go, so the test ends either way.
    let _ = fs::OpenOptions::new()
        .write(true)
        .custom_flags_nonblocking()
        .open(&path);
    assert_eq!(loaded, Ok(false), "the FIFO was waited on or loaded");
    // Opening for the index takes the same care.
    let (sent, got) = std::sync::mpsc::channel();
    let fifo_path = path.clone();
    std::thread::spawn(move || {
        let _ = sent.send(walk::open(&fifo_path).is_some());
    });
    let opened = got.recv_timeout(Duration::from_secs(3));
    let _ = fs::OpenOptions::new()
        .write(true)
        .custom_flags_nonblocking()
        .open(&path);
    assert_eq!(opened, Ok(false));
    fs::remove_dir_all(&dir).unwrap();
}

/// Opening a FIFO's writing end without waiting for a reader.
#[cfg(any(target_os = "linux", target_os = "macos"))]
trait NonBlocking {
    fn custom_flags_nonblocking(&mut self) -> &mut Self;
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl NonBlocking for fs::OpenOptions {
    fn custom_flags_nonblocking(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(walk::NONBLOCK)
    }
}

/// A collection of 256 faces, each of one `cmap` table `length` bytes long at `offset`.
fn collection_of_cmaps(offset: u32, length: u32) -> Vec<u8> {
    let count: u32 = 256;
    let mut out = b"ttcf\x00\x01\x00\x00".to_vec();
    out.extend(count.to_be_bytes());
    let directories = 12 + 4 * count;
    for n in 0..count {
        out.extend((directories + n * 28).to_be_bytes());
    }
    for _ in 0..count {
        out.extend([0, 1, 0, 0]);
        out.extend(1u16.to_be_bytes());
        out.extend([0u8; 6]);
        out.extend(b"cmap");
        out.extend(0u32.to_be_bytes());
        out.extend(offset.to_be_bytes());
        out.extend(length.to_be_bytes());
    }
    out
}

#[test]
fn tables_past_the_end_of_a_file_cost_nothing() {
    // An 8 KB collection whose 256 faces each claim a 4 MiB character map far past its end
    // would take the whole 256 MiB of indexing if each were charged.
    let dir = folder("past-end");
    fs::write(
        dir.join("0.ttc"),
        collection_of_cmaps(0x7000_0000, (4 << 20) - 64),
    )
    .unwrap();
    fs::write(dir.join("1.ttf"), lato().remove(0)).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert!(folders.family("lato", 400, false).is_some());
    let read = folders.searched().unwrap();
    assert!(read < 1 << 20, "{read} bytes charged");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn one_file_takes_only_its_share_of_the_indexing() {
    // 256 faces sharing one 4 MiB character map inside the file: 1 GiB if each were read.
    let dir = folder("share");
    let mut cmaps = collection_of_cmaps(8192, (4 << 20) - 64);
    cmaps.resize(8192 + (4 << 20), 0);
    fs::write(dir.join("0.ttc"), &cmaps).unwrap();
    fs::write(dir.join("1.ttf"), lato().remove(0)).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert!(folders.family("lato", 400, false).is_some());
    let read = folders.searched().unwrap();
    assert!(read <= 17 << 20, "{read} bytes charged");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_folder_past_the_entries_hides_no_later_folder() {
    let (first, second) = (folder("roots-first"), folder("roots-second"));
    for n in 0..200 {
        fs::write(first.join(format!("{n:03}")), b"junk").unwrap();
    }
    fs::write(second.join("lato.ttf"), lato().remove(0)).unwrap();
    let bounds = Bounds {
        entries: 150,
        ..Bounds::default()
    };
    let found = walk::files(&[first.clone(), second.clone()], &bounds);
    let lato = fs::canonicalize(second.join("lato.ttf")).unwrap();
    fs::remove_dir_all(&first).unwrap();
    fs::remove_dir_all(&second).unwrap();
    assert_eq!(found, [lato], "each folder searched has its own allowance");
}

#[test]
fn the_index_counts_what_it_keeps_against_the_budget() {
    let dir = folder("memory");
    fs::write(dir.join("noto.ttf"), crate::fonts::NOTO_SANS).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert_eq!(folders.indexed(), 1);
    let kept = folders.kept();
    let read = folders.searched().unwrap();
    assert!(kept > 300, "{kept} bytes kept");
    // Its tables are read, then what the entry keeps is charged on top.
    let mut file = fs::File::open(dir.join("noto.ttf")).unwrap();
    let directory = sfnt::directory(&mut file, 0).unwrap();
    let tables: u64 = directory
        .records
        .iter()
        .filter(|r| INDEX_TABLES.iter().any(|(t, _)| *t == r.tag))
        .map(|r| u64::from(r.length))
        .sum();
    assert!(
        read >= tables + kept,
        "{read} read, {tables} of tables, {kept} kept"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn faces_sharing_a_table_read_and_pay_for_it_once() {
    // 256 faces of one collection sharing a 600 KB character map, as the weights of a CJK
    // collection do: charged once each, they'd pass the file's 16 MiB share by face 28.
    let dir = folder("shared");
    let mut font = collection_of_cmaps(8192, 600_000);
    font.resize(8192 + 600_000, 0);
    fs::write(dir.join("0.ttc"), &font).unwrap();
    let mut folders = searched(&[&dir], Bounds::default());
    assert_eq!(folders.indexed(), 256, "every face indexed");
    let read = folders.searched().unwrap();
    assert!(read < 2 << 20, "{read} bytes charged");
    fs::remove_dir_all(&dir).unwrap();
}
