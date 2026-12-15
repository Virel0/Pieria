//! `pieria pcm` on a hybrid WavPack file decodes it with the correction file beside it, and
//! without it where there is none: against `pieria-wavpack`'s reference of the file
//! (`tests/files/hybrid.txt` there), the source's samples and `wvunpack -i`'s.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn wavpack_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-wavpack/tests/files")
        .join(name)
}

/// The FNV-1a 64 hash `hybrid.txt` gives: 16-bit samples as 32-bit words, shifted up.
fn hash(s16le: &[u8]) -> String {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &pair in s16le.as_chunks::<2>().0 {
        let word = (i32::from(i16::from_le_bytes(pair)) << 16).to_le_bytes();
        for byte in word {
            h = (h ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
        }
    }
    format!("{h:016x}")
}

fn pcm(path: &Path) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args([
            "pcm".as_ref(),
            path.as_os_str(),
            "--format".as_ref(),
            "s16le".as_ref(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn a_wv_file_decodes_with_the_wvc_file_beside_it() {
    let reference = std::fs::read_to_string(wavpack_file("hybrid.txt")).unwrap();
    let line = reference
        .lines()
        .find(|l| l.starts_with("hybrid-stereo16.wv "))
        .unwrap();
    let f: Vec<&str> = line.split(' ').collect();
    let dir = std::env::temp_dir().join(format!("pieria-cli-wvc-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("alone")).unwrap();
    for (from, to) in [
        ("hybrid-stereo16.wv", "song.wv"),
        ("hybrid-stereo16.wvc", "song.wvc"),
        ("hybrid-stereo16.wv", "alone/song.wv"),
    ] {
        std::fs::copy(wavpack_file(from), dir.join(to)).unwrap();
    }
    let with = pcm(&dir.join("song.wv"));
    let without = pcm(&dir.join("alone/song.wv"));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(hash(&with), f[5]);
    assert_eq!(hash(&without), f[4]);
}
