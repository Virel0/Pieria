//! The commands looked for in a subtitle's lines: a short list of what fetches or runs a
//! program, written as their makers document them. Others, and disguised ones, aren't told.

use crate::kind::Kind;

/// Each as it's reported, in lower case. A space stands for any stretch of them.
pub(super) const COMMANDS: &[&str] = &[
    // Windows.
    "powershell -",
    "powershell.exe",
    "pwsh -",
    "cmd /c",
    "cmd.exe",
    "invoke-webrequest",
    "invoke-expression",
    "downloadstring(",
    "frombase64string",
    "mshta http",
    "mshta.exe",
    "certutil -",
    "bitsadmin /",
    "rundll32",
    "regsvr32",
    "schtasks /create",
    "wscript.shell",
    // Unix shells.
    "#!/",
    "/bin/sh",
    "/bin/bash",
    "chmod +x",
    "curl -",
    "curl http",
    "wget -",
    "wget http",
    "base64 -d",
    // Web pages.
    "<script",
    "javascript:",
];

/// An event an SSA script gives a program to run with (the SSA v4 script format, `Command`).
pub(super) const EVENT: &str = "command:";

/// The listed commands in `line`, of a file in `format`.
pub(super) fn find(line: &str, format: Kind) -> Vec<&'static str> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let line = words.join(" ").to_ascii_lowercase();
    let mut found = Vec::new();
    if format == Kind::Ass && line.starts_with(EVENT) {
        found.push(EVENT);
    }
    let is_there = |command: &&&str| {
        // Setting up a search costs more than a short line does.
        let fits = command.len() <= line.len();
        let mut places = fits
            .then(|| line.match_indices(**command))
            .into_iter()
            .flatten();
        places.any(|(at, _)| {
            // Not the end of a longer word.
            let before = line.get(..at).and_then(|l| l.chars().next_back());
            !(command.starts_with(char::is_alphanumeric)
                && before.is_some_and(char::is_alphanumeric))
        })
    };
    found.extend(COMMANDS.iter().filter(is_there));
    found
}
