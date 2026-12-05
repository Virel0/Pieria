use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn refuses_arguments_it_doesnt_know() {
    for list in [
        &[][..],
        &["probe"],
        &["probe", "a", "b"],
        &["describe", "a"],
    ] {
        assert_eq!(run(&args(list)).map_err(|f| f.code), Err(2), "{list:?}");
    }
}

#[test]
fn tells_why_it_stopped_by_its_status() {
    let code = |e| failure(e).code;
    assert_eq!(
        code(Error::Read {
            at: 0,
            kind: io::ErrorKind::PermissionDenied
        }),
        3
    );
    assert_eq!(code(Error::Unsupported { at: 0, what: "x" }), 4);
    assert_eq!(code(Error::Invalid { at: 9, what: "x" }), 5);
    assert_eq!(code(Error::Truncated { at: 9 }), 5);
}
