use std::ffi::OsString;

use super::run;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn takes_one_file_and_one_option() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    assert!(run(&args(&[file])).is_ok());
    assert!(run(&args(&[file, "--full"])).is_ok());
    assert!(run(&args(&["--full", file])).is_ok());
    for refused in [&[][..], &["--full"], &[file, "--quick"], &[file, file]] {
        assert_eq!(run(&args(refused)).unwrap_err().code, 2, "{refused:?}");
    }
}

#[test]
fn a_file_that_cant_be_read_has_status_3() {
    assert_eq!(run(&args(&["/nowhere/at/all.mkv"])).unwrap_err().code, 3);
    let folder = env!("CARGO_MANIFEST_DIR");
    assert_eq!(run(&args(&[folder])).unwrap_err().code, 3);
}
