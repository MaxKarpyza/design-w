//! The command line: `figcraft [files…]`. Anything that isn't a flag is a file to open, as a path
//! or a `file://` URL (the Linux desktop entry passes URLs, `%U`). Any `--flag` is unknown and
//! stops the app at startup (#836). After a bare `--`, every argument is a file.

/// What the app was started with.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub files: Vec<String>,
    /// `--flags` the app doesn't know, as given.
    pub unknown: Vec<String>,
}

/// The path a local `file://` URL names (`%XX` escapes decoded); `None` for anything else.
pub fn file_url_path(arg: &str) -> Option<String> {
    let rest = arg.get(..7).filter(|s| s.eq_ignore_ascii_case("file://")).and(arg.get(7..))?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    // `file:///C:/…` on Windows.
    let drive = matches!(path.as_bytes().get(1..3), Some([l, b':']) if l.is_ascii_alphabetic());
    Some(if cfg!(windows) && drive { path.get(1..).unwrap_or_default().to_string() } else { path })
}

/// Read the arguments after the program name.
pub fn parse(args: &[String]) -> Args {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            out.files.extend(it.by_ref().cloned());
            break;
        }
        if let Some(path) = file_url_path(a) {
            out.files.push(path);
        } else if a.starts_with("--") {
            out.unknown.push(a.clone());
        } else {
            out.files.push(a.clone());
        }
    }
    out
}
