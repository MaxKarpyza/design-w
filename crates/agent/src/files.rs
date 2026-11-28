//! File tools (R27.3).
//!
//! Three tools, not more. Access is confined to roots: the open document's folder and the folders
//! the user added. A write over an existing file needs a read of that file earlier in the run, and
//! the file must not have changed on disk since — otherwise the agent is editing from memory.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::tools::ToolEnvelope;

/// Largest file `file_read` returns whole; past it the caller must read a range.
pub const MAX_READ_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRoot {
    pub path: PathBuf,
    /// The open document's folder: creation here needs no confirmation.
    pub is_document: bool,
}

/// Where the agent may read and write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRoots {
    roots: Vec<FileRoot>,
}

impl FileRoots {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_document_folder(&mut self, folder: impl Into<PathBuf>) {
        self.add(folder.into(), true);
    }

    pub fn add_user_folder(&mut self, folder: impl Into<PathBuf>) {
        self.add(folder.into(), false);
    }

    fn add(&mut self, folder: PathBuf, is_document: bool) {
        let Ok(canonical) = std::fs::canonicalize(&folder) else {
            return;
        };
        if self.roots.iter().any(|r| r.path == canonical) {
            return;
        }
        self.roots.push(FileRoot { path: canonical, is_document });
    }

    pub fn roots(&self) -> &[FileRoot] {
        &self.roots
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// Resolves `path` (absolute, or relative to a root) to a canonical path inside a root.
    /// A file that does not exist yet resolves through its parent, so a write can create it.
    pub fn resolve(&self, path: &str) -> Result<Resolved, FileError> {
        let candidate = PathBuf::from(path);
        let candidates: Vec<PathBuf> =
            if candidate.is_absolute() { vec![candidate] } else { self.roots.iter().map(|r| r.path.join(&candidate)).collect() };
        for candidate in candidates {
            if has_parent_escape(&candidate) {
                continue;
            }
            let resolved = if candidate.exists() {
                std::fs::canonicalize(&candidate).map_err(|_| FileError::NotFound)?
            } else {
                let Some(parent) = candidate.parent() else {
                    continue;
                };
                let Ok(parent) = std::fs::canonicalize(parent) else {
                    continue;
                };
                parent.join(candidate.file_name().unwrap_or_default())
            };
            if let Some(root) = self.roots.iter().find(|r| resolved.starts_with(&r.path)) {
                return Ok(Resolved { path: resolved, root: root.path.clone(), is_document: root.is_document });
            }
        }
        Err(FileError::Outside)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub path: PathBuf,
    pub root: PathBuf,
    pub is_document: bool,
}

/// A `..` that climbs above where it starts.
fn has_parent_escape(path: &Path) -> bool {
    let mut depth = 0i32;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            Component::RootDir | Component::Prefix(_) => depth = 0,
            Component::CurDir => {}
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub hash: u64,
}

fn stamp(path: &Path) -> Result<Stamp, FileError> {
    let bytes = std::fs::read(path).map_err(|_| FileError::NotFound)?;
    Ok(Stamp { len: bytes.len() as u64, hash: fnv(&bytes) })
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileError {
    Outside,
    NotFound,
    NotAFile,
    NotADirectory,
    /// The file was never read in this run (R27.3).
    NotRead,
    /// The file changed on disk since it was read (R27.3).
    Changed,
    /// Overwriting needs the user's confirmation (R14).
    NeedsConfirmation,
    TooLarge(u64),
    Io(String),
}

impl FileError {
    pub fn code(&self) -> &'static str {
        match self {
            FileError::Outside => "permission_denied",
            FileError::NotFound => "not_found",
            FileError::NotAFile => "not_a_file",
            FileError::NotADirectory => "not_a_directory",
            FileError::NotRead => "read_required",
            FileError::Changed => "changed_on_disk",
            FileError::NeedsConfirmation => "confirmation_required",
            FileError::TooLarge(_) => "too_large",
            FileError::Io(_) => "io_error",
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            FileError::Outside => "the agent may only touch the document's folder and folders the user added",
            FileError::NotFound => "check the path with file_list",
            FileError::NotAFile => "the path is a folder; use file_list",
            FileError::NotADirectory => "the path is a file; file_read reads it",
            FileError::NotRead => "read the file with file_read first, then write the change",
            FileError::Changed => "the file changed on disk since it was read: read it again before writing",
            FileError::NeedsConfirmation => "ask the user before overwriting an existing file outside the document's folder",
            FileError::TooLarge(_) => "read a range instead of the whole file",
            FileError::Io(_) => "check the path and permissions",
        }
    }
}

/// What the run remembers about the files it read, so a write cannot undo an edit made elsewhere.
#[derive(Clone, Debug, Default)]
pub struct FileLedger {
    read: std::collections::HashMap<PathBuf, Stamp>,
}

impl FileLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, path: &Path, stamp: Stamp) {
        self.read.insert(path.to_path_buf(), stamp);
    }

    pub fn stamp_of(&self, path: &Path) -> Option<&Stamp> {
        self.read.get(path)
    }

    pub fn clear(&mut self) {
        self.read.clear();
    }
}

/// The three file tools.
#[derive(Debug, Default)]
pub struct FileTools {
    pub roots: FileRoots,
    pub ledger: FileLedger,
}

impl FileTools {
    pub fn new(roots: FileRoots) -> Self {
        Self { roots, ledger: FileLedger::new() }
    }

    pub fn read(&mut self, args: &Value) -> ToolEnvelope {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolEnvelope::err("invalid_params", "`path` is required").with_hint("file_list shows the paths inside the roots");
        };
        let resolved = match self.roots.resolve(path) {
            Ok(resolved) => resolved,
            Err(error) => return refusal(&error),
        };
        if resolved.path.is_dir() {
            return refusal(&FileError::NotAFile);
        }
        let bytes = match std::fs::read(&resolved.path) {
            Ok(bytes) => bytes,
            Err(_) => return refusal(&FileError::NotFound),
        };
        let len = bytes.len() as u64;
        if len > MAX_READ_BYTES && args.get("start").is_none() && args.get("end").is_none() {
            return refusal(&FileError::TooLarge(len));
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return ToolEnvelope::err("not_text", "the file is not UTF-8 text")
                .with_hint("binary files cannot be read as text; attach an image instead of reading it");
        };
        self.ledger.record(&resolved.path, Stamp { len, hash: fnv(text.as_bytes()) });
        let lines: Vec<&str> = text.lines().collect();
        let start = args.get("start").and_then(Value::as_u64).unwrap_or(0) as usize;
        let end = args.get("end").and_then(Value::as_u64).map_or(lines.len(), |e| e as usize).min(lines.len());
        let start = start.min(lines.len());
        let selected: Vec<&str> = lines.get(start..end).unwrap_or(&[]).to_vec();
        let truncated = end < lines.len() || start > 0;
        ToolEnvelope::ok(json!({
            "path": resolved.path.to_string_lossy(),
            "bytes": len,
            "lines": lines.len(),
            "range": {"start": start, "end": end},
            "truncated": truncated,
            "text": selected.join("\n"),
        }))
    }

    /// `confirm` is the user's answer to the overwrite prompt (R14).
    pub fn write(&mut self, args: &Value, confirm: bool) -> ToolEnvelope {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolEnvelope::err("invalid_params", "`path` is required");
        };
        let Some(content) = args.get("content").and_then(Value::as_str) else {
            return ToolEnvelope::err("invalid_params", "`content` is required").with_hint("send the whole file body as a string");
        };
        let resolved = match self.roots.resolve(path) {
            Ok(resolved) => resolved,
            Err(error) => return refusal(&error),
        };
        // The project context file is the prompt block; past its hard limit it must be compacted,
        // not grown (R28.4).
        if resolved.path.file_name().and_then(|n| n.to_str()) == Some(crate::project::FILE_NAME)
            && content.chars().count() > crate::project::HARD_LIMIT
        {
            return ToolEnvelope::err(
                "project_context_too_large",
                format!(
                    "{} would be {} characters, past the {} limit",
                    crate::project::FILE_NAME,
                    content.chars().count(),
                    crate::project::HARD_LIMIT
                ),
            )
            .with_hint("rewrite the file as a summary: drop cancelled decisions, fold finished work, keep the user notes");
        }
        let existed = resolved.path.exists();
        if existed {
            let current = match stamp(&resolved.path) {
                Ok(stamp) => stamp,
                Err(error) => return refusal(&error),
            };
            match self.ledger.stamp_of(&resolved.path) {
                None => return refusal(&FileError::NotRead),
                Some(read) if *read != current => return refusal(&FileError::Changed),
                Some(_) => {}
            }
            if !resolved.is_document && !confirm {
                return refusal(&FileError::NeedsConfirmation);
            }
        }
        if let Some(parent) = resolved.path.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return refusal(&FileError::Io("cannot create the folder".into()));
        }
        if std::fs::write(&resolved.path, content).is_err() {
            return refusal(&FileError::Io("cannot write the file".into()));
        }
        self.ledger.record(&resolved.path, Stamp { len: content.len() as u64, hash: fnv(content.as_bytes()) });
        ToolEnvelope::ok(json!({
            "path": resolved.path.to_string_lossy(),
            "created": !existed,
            "bytes": content.len(),
        }))
    }

    pub fn list(&mut self, args: &Value) -> ToolEnvelope {
        let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let resolved = match self.roots.resolve(path) {
            Ok(resolved) => resolved,
            Err(error) => return refusal(&error),
        };
        if resolved.path.is_file() {
            return refusal(&FileError::NotADirectory);
        }
        let Ok(entries) = std::fs::read_dir(&resolved.path) else {
            return refusal(&FileError::NotFound);
        };
        let mut list: Vec<Value> = entries
            .flatten()
            .map(|entry| {
                let meta = entry.metadata().ok();
                let kind = if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) { "folder" } else { "file" };
                json!({
                    "name": entry.file_name().to_string_lossy(),
                    "type": kind,
                    "bytes": meta.as_ref().map(|m| m.len()),
                })
            })
            .collect();
        list.sort_by(|a, b| a["name"].as_str().unwrap_or_default().cmp(b["name"].as_str().unwrap_or_default()));
        ToolEnvelope::ok(json!({"path": resolved.path.to_string_lossy(), "entries": list}))
    }
}

fn refusal(error: &FileError) -> ToolEnvelope {
    let message = match error {
        FileError::TooLarge(len) => format!("the file is {len} bytes; read it in ranges with start/end"),
        FileError::Io(detail) => detail.clone(),
        other => format!("{other:?}"),
    };
    ToolEnvelope::err(error.code(), message).with_hint(error.hint())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("design-s-files-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tools(temp: &Temp) -> FileTools {
        let mut roots = FileRoots::new();
        roots.add_document_folder(temp.path());
        FileTools::new(roots)
    }

    #[test]
    fn a_new_file_is_created_without_confirmation() {
        let temp = Temp::new("create");
        let mut tools = tools(&temp);
        let envelope = tools.write(&json!({"path": "notes.md", "content": "# Notes"}), false);
        assert!(envelope.ok, "{}", envelope.to_text());
        assert_eq!(envelope.data["created"], true);
        assert_eq!(std::fs::read_to_string(temp.path().join("notes.md")).expect("written"), "# Notes");
    }

    #[test]
    fn a_write_outside_the_roots_is_refused() {
        let temp = Temp::new("outside");
        let mut tools = tools(&temp);
        let envelope = tools.write(&json!({"path": "/etc/design-s-test", "content": "x"}), true);
        assert!(!envelope.ok);
        assert!(envelope.to_text().contains("permission_denied"));
    }

    #[test]
    fn a_parent_escape_is_refused() {
        let temp = Temp::new("escape");
        let mut tools = tools(&temp);
        let envelope = tools.read(&json!({"path": "../../etc/passwd"}));
        assert!(!envelope.ok);
        assert!(envelope.to_text().contains("permission_denied"));
    }

    #[test]
    fn overwriting_needs_a_read_first() {
        let temp = Temp::new("readfirst");
        std::fs::write(temp.path().join("a.txt"), "one").expect("seed");
        let mut tools = tools(&temp);
        let refused = tools.write(&json!({"path": "a.txt", "content": "two"}), true);
        assert!(!refused.ok);
        assert!(refused.to_text().contains("read_required"));

        let read = tools.read(&json!({"path": "a.txt"}));
        assert!(read.ok);
        let written = tools.write(&json!({"path": "a.txt", "content": "two"}), true);
        assert!(written.ok, "{}", written.to_text());
        assert_eq!(std::fs::read_to_string(temp.path().join("a.txt")).expect("written"), "two");
    }

    #[test]
    fn a_change_on_disk_between_read_and_write_is_refused() {
        let temp = Temp::new("changed");
        std::fs::write(temp.path().join("a.txt"), "one").expect("seed");
        let mut tools = tools(&temp);
        assert!(tools.read(&json!({"path": "a.txt"})).ok);
        std::fs::write(temp.path().join("a.txt"), "someone else").expect("external edit");
        let refused = tools.write(&json!({"path": "a.txt", "content": "two"}), true);
        assert!(!refused.ok);
        assert!(refused.to_text().contains("changed_on_disk"));
        assert_eq!(std::fs::read_to_string(temp.path().join("a.txt")).expect("kept"), "someone else");
    }

    #[test]
    fn a_user_folder_overwrite_needs_confirmation() {
        let temp = Temp::new("confirm");
        let extra = Temp::new("confirm-extra");
        std::fs::write(extra.path().join("b.txt"), "one").expect("seed");
        let mut roots = FileRoots::new();
        roots.add_document_folder(temp.path());
        roots.add_user_folder(extra.path());
        let mut tools = FileTools::new(roots);
        assert!(tools.read(&json!({"path": extra.path().join("b.txt").to_string_lossy()})).ok);
        let refused = tools.write(&json!({"path": extra.path().join("b.txt").to_string_lossy(), "content": "two"}), false);
        assert!(!refused.ok);
        assert!(refused.to_text().contains("confirmation_required"));
        let allowed = tools.write(&json!({"path": extra.path().join("b.txt").to_string_lossy(), "content": "two"}), true);
        assert!(allowed.ok, "{}", allowed.to_text());
    }

    #[test]
    fn reading_a_range_reports_the_window() {
        let temp = Temp::new("range");
        std::fs::write(temp.path().join("a.txt"), "l1\nl2\nl3\nl4").expect("seed");
        let mut tools = tools(&temp);
        let envelope = tools.read(&json!({"path": "a.txt", "start": 1, "end": 3}));
        assert!(envelope.ok, "{}", envelope.to_text());
        assert_eq!(envelope.data["text"], "l2\nl3");
        assert_eq!(envelope.data["truncated"], true);
    }

    #[test]
    fn list_reports_names_and_sizes() {
        let temp = Temp::new("list");
        std::fs::write(temp.path().join("a.txt"), "12345").expect("seed");
        std::fs::create_dir_all(temp.path().join("sub")).expect("dir");
        let mut tools = tools(&temp);
        let envelope = tools.list(&json!({}));
        assert!(envelope.ok, "{}", envelope.to_text());
        let entries = envelope.data["entries"].as_array().expect("entries");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["name"], "a.txt");
        assert_eq!(entries[0]["bytes"], 5);
        assert_eq!(entries[1]["type"], "folder");
    }

    #[test]
    fn reading_a_folder_says_to_list_it() {
        let temp = Temp::new("folderread");
        std::fs::create_dir_all(temp.path().join("sub")).expect("dir");
        let mut tools = tools(&temp);
        let envelope = tools.read(&json!({"path": "sub"}));
        assert!(!envelope.ok);
        assert!(envelope.to_text().contains("not_a_file"));
    }

    #[test]
    fn the_project_context_file_has_a_hard_limit() {
        let temp = Temp::new("project-limit");
        let mut tools = tools(&temp);
        let too_long = "x".repeat(crate::project::HARD_LIMIT + 1);
        let refused = tools.write(&json!({"path": crate::project::FILE_NAME, "content": too_long}), false);
        assert!(!refused.ok);
        assert!(refused.to_text().contains("project_context_too_large"));
        let ok = tools.write(&json!({"path": crate::project::FILE_NAME, "content": "# P\n## Project\nA\n"}), false);
        assert!(ok.ok, "{}", ok.to_text());
    }

    #[test]
    fn a_binary_file_is_not_text() {
        let temp = Temp::new("binary");
        std::fs::write(temp.path().join("a.bin"), [0xff, 0xfe, 0x00]).expect("seed");
        let mut tools = tools(&temp);
        let envelope = tools.read(&json!({"path": "a.bin"}));
        assert!(!envelope.ok);
        assert!(envelope.to_text().contains("not_text"));
    }
}
