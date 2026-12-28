use super::*;

fn film() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../pieria-audio/tests/files/opus.webm"
    ))
    .unwrap()
}

fn of(data: &[u8], extension: &str) -> Report {
    identify(
        data,
        Some(extension),
        Depth::StartAndEnd,
        &Limits::default(),
    )
    .unwrap()
}

#[test]
fn an_archive_with_a_films_name_doesnt_fit_it() {
    let r = of(b"Rar!\x1A\x07\x01\0 and so on", "M2TS");
    assert_eq!((r.kind, r.group), (Kind::Rar, Group::Archive));
    assert_eq!(r.extension.as_deref(), Some("m2ts"));
    assert_eq!(r.extension_group, Some(Group::Media));
    assert_eq!(r.extension_fits, Some(false));
    assert_eq!((r.problem, r.unsupported), (None, None));
}

#[test]
fn text_is_a_script_by_its_name() {
    let commands = b"Write-Output 'hello'\n";
    assert_eq!(of(commands, "ps1").kind, Kind::Script);
    let r = of(commands, "srt");
    assert_eq!((r.kind, r.extension_fits), (Kind::Text, Some(false)));
}

#[test]
fn a_film_is_known_past_what_is_put_before_it() {
    let film = film();
    assert_eq!(of(&film, "webm").kind, Kind::WebM);
    let mut late = vec![0x81; 70_000];
    late.extend(&film);
    let r = of(&late, "webm");
    assert_eq!((r.kind, r.extension_fits), (Kind::WebM, Some(true)));
    late[..70_000].fill(b' ');
    assert_eq!(of(&late, "webm").kind, Kind::WebM, "text at first");
}

#[test]
fn a_damaged_film_says_what_is_wrong_and_keeps_its_kind() {
    let r = of(&film()[..60], "webm");
    assert_eq!(r.kind, Kind::Matroska);
    assert!(r.problem.is_some());
}

#[test]
fn an_extension_is_a_short_plain_word() {
    let r = of(b"text", "part 2 of a name");
    assert_eq!((r.extension, r.extension_fits), (None, None));
    let r = of(b"text", "part");
    assert_eq!(
        (r.extension.as_deref(), r.extension_fits),
        (Some("part"), None)
    );
}
