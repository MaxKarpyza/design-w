//! Command-line parsing: files and unknown flags.

use crate::args::{Args, file_url_path, parse};

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(ToString::to_string).collect()
}

#[test]
fn files_are_parsed_in_order() {
    assert_eq!(parse(&args(&[])), Args::default());
    assert_eq!(parse(&args(&["a.figcraft", "b.svg"])), Args { files: args(&["a.figcraft", "b.svg"]), ..Args::default() });
    // Single-dash arguments are files.
    assert_eq!(parse(&args(&["-x", "a.figcraft"])).files, args(&["-x", "a.figcraft"]));
}

#[test]
fn unknown_flags_are_refused_never_ignored() {
    // #836: a mistyped flag must stop the app, not start it with a surprising state. Both forms,
    // with and without `=`.
    let a = parse(&args(&["--verbose", "--write-roots=out", "--remote"]));
    assert_eq!(a.unknown, args(&["--verbose", "--write-roots=out", "--remote"]));
    assert!(a.files.is_empty(), "a flag's value is not taken as a file");
}

#[test]
fn after_a_bare_dash_dash_every_argument_is_a_file() {
    let a = parse(&args(&["--verbose", "--", "--odd.figcraft", "--write-root=x"]));
    assert_eq!(a.unknown, args(&["--verbose"]));
    assert_eq!(a.files, args(&["--odd.figcraft", "--write-root=x"]));
}

#[test]
fn file_urls_are_paths() {
    // What a Linux desktop passes for `%U`.
    let a = parse(&args(&["file:///home/ada/My%20Designs/a+b.figcraft", "FILE://localhost/tmp/x.svg"]));
    assert_eq!(a.files, args(&["/home/ada/My Designs/a+b.figcraft", "/tmp/x.svg"]), "spaces decoded, plus signs kept");
    assert_eq!(file_url_path("file:///%E2%82%AC.png").as_deref(), Some("/€.png"));
    let win = file_url_path("file:///C:/Designs/a.figcraft");
    assert_eq!(win.as_deref(), Some(if cfg!(windows) { "C:/Designs/a.figcraft" } else { "/C:/Designs/a.figcraft" }));
    for bad in ["file://server/share/a.svg", "file:///broken%2", "file:///bad%zz", "file:///%FF", "file:", "fi", "ü€file:///x"] {
        assert_eq!(file_url_path(bad), None, "{bad}");
    }
}
