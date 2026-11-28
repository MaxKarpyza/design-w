//! The project context file, `DESIGN-W.md`, next to a design (R28).
//!
//! A project is a folder, not a container: the `.designw` file stays a plain file, and the folder
//! carries a short, fixed-structure context that is injected into the system prompt. The injection
//! budget is the file's limit, and a write that would push it past the hard cap is refused so a
//! file cannot quietly grow into something the agent only sees truncated (R28.4).

use std::path::{Path, PathBuf};

use crate::context::truncate_with_tail;

/// The file name.
pub const FILE_NAME: &str = "DESIGN-W.md";
/// Its name before the rename: an existing project's file is still found (a write after
/// compaction lands under the new name).
pub const LEGACY_FILE_NAME: &str = "DESIGN-S.md";
/// What the prompt carries; past it the agent must compact the file (R28.4).
pub const INJECT_LIMIT: usize = 6_000;
/// A write that would make the file longer is refused (R28.4).
pub const HARD_LIMIT: usize = 12_000;

/// The fixed sections (R28.4). A heading in either shipped language names the same section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Project,
    Decisions,
    State,
    Remaining,
    UserNotes,
}

impl Section {
    pub const ALL: [Section; 5] = [Section::Project, Section::Decisions, Section::State, Section::Remaining, Section::UserNotes];

    /// The canonical heading the file is written with.
    pub fn heading(self) -> &'static str {
        match self {
            Section::Project => "Project",
            Section::Decisions => "Decisions",
            Section::State => "State",
            Section::Remaining => "Remaining",
            Section::UserNotes => "User notes",
        }
    }

    /// Recognises the canonical heading and the Russian one the spec names.
    pub fn parse(heading: &str) -> Option<Self> {
        let heading = heading.trim();
        Some(match heading {
            "Project" | "Проект" => Section::Project,
            "Decisions" | "Решения" => Section::Decisions,
            "State" | "Состояние" => Section::State,
            "Remaining" | "Осталось" => Section::Remaining,
            "User notes" | "Заметки пользователя" => Section::UserNotes,
            _ => return None,
        })
    }
}

/// A parsed `DESIGN-W.md`. Sections the user added under another heading are kept, not dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectContext {
    title: String,
    sections: Vec<(Section, String)>,
    extra: Vec<(String, String)>,
}

impl ProjectContext {
    /// The empty structure, with a title and all five headings.
    pub fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), sections: Section::ALL.iter().map(|s| (*s, String::new())).collect(), extra: Vec::new() }
    }

    pub fn parse(text: &str) -> Self {
        let mut context = Self::default();
        let mut current: Option<(String, String)> = None;
        for line in text.lines() {
            if let Some(heading) = line.strip_prefix("## ") {
                if let Some((heading, body)) = current.take() {
                    context.push_heading(heading, body);
                }
                current = Some((heading.trim().to_string(), String::new()));
            } else if let Some(title) = line.strip_prefix("# ")
                && current.is_none()
                && context.title.is_empty()
            {
                context.title = title.trim().to_string();
            } else if let Some((_, body)) = current.as_mut() {
                body.push_str(line);
                body.push('\n');
            }
        }
        if let Some((heading, body)) = current.take() {
            context.push_heading(heading, body);
        }
        context
    }

    fn push_heading(&mut self, heading: String, body: String) {
        let body = body.trim().to_string();
        match Section::parse(&heading) {
            Some(section) => {
                if let Some(slot) = self.sections.iter_mut().find(|(s, _)| *s == section) {
                    if !slot.1.is_empty() {
                        slot.1.push('\n');
                    }
                    slot.1.push_str(&body);
                } else {
                    self.sections.push((section, body));
                }
            }
            None => self.extra.push((heading, body)),
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn section(&self, section: Section) -> &str {
        self.sections.iter().find(|(s, _)| *s == section).map(|(_, body)| body.as_str()).unwrap_or("")
    }

    pub fn set(&mut self, section: Section, body: impl Into<String>) {
        let body = body.into();
        match self.sections.iter_mut().find(|(s, _)| *s == section) {
            Some(slot) => slot.1 = body,
            None => self.sections.push((section, body)),
        }
    }

    /// The file text: title, then the five sections in their fixed order, then any user headings.
    pub fn render(&self) -> String {
        let title = if self.title.is_empty() { "DESIGN-W" } else { self.title.as_str() };
        let mut out = format!("# {title}\n");
        for section in Section::ALL {
            out.push_str(&format!("\n## {}\n", section.heading()));
            let body = self.section(section);
            if !body.is_empty() {
                out.push_str(body.trim_end());
                out.push('\n');
            }
        }
        for (heading, body) in &self.extra {
            out.push_str(&format!("\n## {heading}\n"));
            if !body.is_empty() {
                out.push_str(body.trim_end());
                out.push('\n');
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.render().chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.section(Section::Project).is_empty()
            && self.section(Section::Decisions).is_empty()
            && self.section(Section::State).is_empty()
            && self.section(Section::Remaining).is_empty()
            && self.section(Section::UserNotes).is_empty()
    }

    /// The text the system prompt carries. Past [`INJECT_LIMIT`] it is truncated with an honest
    /// tail, so the agent sees that the file needs compacting instead of guessing (R4.1, R28.4).
    pub fn inject(&self) -> String {
        truncate_with_tail(&self.render(), INJECT_LIMIT)
    }

    /// Whether the file is past the prompt budget and needs compacting.
    pub fn needs_compaction(&self) -> bool {
        self.len() > INJECT_LIMIT
    }

    /// Refuses a write that would pass the hard cap (R28.4).
    pub fn check_write(&self) -> Result<(), ProjectError> {
        let len = self.len();
        if len > HARD_LIMIT {
            return Err(ProjectError::TooLarge { len, limit: HARD_LIMIT });
        }
        Ok(())
    }

    /// Compaction: the proposal replaces the agent's sections, but the user's notes and any section
    /// the user filled in that the proposal left empty stay (R28.4).
    pub fn merge_rewrite(existing: &Self, proposed: Self) -> Self {
        let mut merged = proposed;
        merged.title = if merged.title.is_empty() { existing.title.clone() } else { merged.title.clone() };
        // The user's notes are never touched.
        merged.set(Section::UserNotes, existing.section(Section::UserNotes).to_string());
        for section in Section::ALL {
            if section == Section::UserNotes {
                continue;
            }
            if merged.section(section).is_empty() && !existing.section(section).is_empty() {
                merged.set(section, existing.section(section).to_string());
            }
        }
        // Headings the user added are kept.
        for (heading, body) in &existing.extra {
            if !merged.extra.iter().any(|(h, _)| h == heading) {
                merged.extra.push((heading.clone(), body.clone()));
            }
        }
        merged
    }

    /// Reads the file beside `document`, if it is there (R28.3: no file, no pretence). A project
    /// created before the rename carries `DESIGN-S.md`; it is still found.
    pub fn discover(document: &Path) -> Option<PathBuf> {
        let folder = document.parent()?;
        let path = folder.join(FILE_NAME);
        if path.is_file() {
            return Some(path);
        }
        let legacy = folder.join(LEGACY_FILE_NAME);
        legacy.is_file().then_some(legacy)
    }

    pub fn from_file(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    /// Writes the file, refusing anything past the hard cap.
    pub fn write_to(&self, path: &Path) -> Result<(), ProjectError> {
        self.check_write()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| ProjectError::Io(e.to_string()))?;
        }
        std::fs::write(path, self.render()).map_err(|e| ProjectError::Io(e.to_string()))
    }
}

/// Where a created project's files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPaths {
    pub folder: PathBuf,
    pub design: PathBuf,
    pub context: PathBuf,
}

/// Creates a project folder with its design file and context file (R28.1): no `assets/` folder,
/// because images live inside the `.designw` file.
pub fn create(folder: &Path, name: &str) -> Result<ProjectPaths, ProjectError> {
    if name.trim().is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(ProjectError::BadName(name.to_string()));
    }
    std::fs::create_dir_all(folder).map_err(|e| ProjectError::Io(e.to_string()))?;
    let design = folder.join(format!("{name}.designw"));
    let context = folder.join(FILE_NAME);
    if design.exists() || context.exists() {
        return Err(ProjectError::Exists(folder.to_path_buf()));
    }
    let doc = design_w_doc::Document::new(name);
    let bytes = design_w_format::save_bytes(&doc, None).map_err(|e| ProjectError::Io(e.to_string()))?;
    std::fs::write(&design, bytes).map_err(|e| ProjectError::Io(e.to_string()))?;
    std::fs::write(&context, template(name)).map_err(|e| ProjectError::Io(e.to_string()))?;
    Ok(ProjectPaths { folder: folder.to_path_buf(), design, context })
}

/// A new project's starting file (R28.1).
pub fn template(project_name: &str) -> String {
    let mut context = ProjectContext::new(project_name);
    context.set(Section::Project, format!("{project_name} — a DESIGN-W project. The design file sits in this folder; there is no assets folder: images live inside the .designw file."));
    context.set(Section::State, "New project. Nothing designed yet.");
    context.render()
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProjectError {
    #[error("the file would be {len} characters, past the {limit} hard limit: compact it first")]
    TooLarge { len: usize, limit: usize },
    #[error("the file could not be written: {0}")]
    Io(String),
    #[error("{0:?} is not usable as a project name")]
    BadName(String),
    #[error("a project already exists in {0}")]
    Exists(PathBuf),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_context_has_the_five_sections_in_order() {
        let text = ProjectContext::new("Shop").render();
        let headings: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("## ")).collect();
        assert_eq!(headings, vec!["Project", "Decisions", "State", "Remaining", "User notes"]);
    }

    #[test]
    fn parse_and_render_round_trip() {
        let mut context = ProjectContext::new("Shop");
        context.set(Section::Decisions, "- cards use the 8 px grid");
        context.set(Section::UserNotes, "Do not rename layers.");
        let text = context.render();
        let parsed = ProjectContext::parse(&text);
        assert_eq!(parsed.title(), "Shop");
        assert_eq!(parsed.section(Section::Decisions), "- cards use the 8 px grid");
        assert_eq!(parsed.section(Section::UserNotes), "Do not rename layers.");
        assert_eq!(parsed.render(), text);
    }

    #[test]
    fn russian_headings_are_the_same_sections() {
        let text = "# Проект\n## Проект\nМагазин\n## Решения\n- сетка 8\n## Заметки пользователя\nНе трогать имена\n";
        let parsed = ProjectContext::parse(text);
        assert_eq!(parsed.section(Section::Project), "Магазин");
        assert_eq!(parsed.section(Section::Decisions), "- сетка 8");
        assert_eq!(parsed.section(Section::UserNotes), "Не трогать имена");
    }

    #[test]
    fn unknown_user_headings_survive_a_round_trip() {
        let text = "# P\n## Project\nX\n## Ideas\nSome idea\n";
        let parsed = ProjectContext::parse(text);
        assert!(parsed.render().contains("## Ideas\nSome idea"));
    }

    #[test]
    fn the_write_guard_stops_a_file_past_the_hard_limit() {
        let mut context = ProjectContext::new("Big");
        context.set(Section::State, "x".repeat(HARD_LIMIT));
        let error = context.check_write().expect_err("too large");
        assert_eq!(error, ProjectError::TooLarge { len: context.len(), limit: HARD_LIMIT });
        assert!(matches!(context.write_to(Path::new("/tmp/never-written.md")), Err(ProjectError::TooLarge { .. })));
    }

    #[test]
    fn injection_is_capped_and_says_what_is_missing() {
        let mut context = ProjectContext::new("Big");
        context.set(Section::State, "y".repeat(INJECT_LIMIT + 500));
        let injected = context.inject();
        assert!(injected.chars().count() <= INJECT_LIMIT + 80);
        assert!(injected.contains("more characters not shown"));
        assert!(context.needs_compaction());
    }

    #[test]
    fn compaction_keeps_the_user_notes_and_their_sections() {
        let mut existing = ProjectContext::new("Shop");
        existing.set(Section::Project, "A shop.");
        existing.set(Section::Remaining, "- checkout flow");
        existing.set(Section::UserNotes, "Keep the logo layer name.");
        let mut proposed = ProjectContext::new("Shop");
        proposed.set(Section::Project, "A shop, compactly.");
        let merged = ProjectContext::merge_rewrite(&existing, proposed);
        assert_eq!(merged.section(Section::Project), "A shop, compactly.");
        assert_eq!(merged.section(Section::Remaining), "- checkout flow", "a section the proposal left empty stays");
        assert_eq!(merged.section(Section::UserNotes), "Keep the logo layer name.");
    }

    #[test]
    fn discover_looks_beside_the_document() {
        let dir = std::env::temp_dir().join(format!("design-w-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let doc = dir.join("a.designw");
        std::fs::write(&doc, b"").expect("doc");
        assert!(ProjectContext::discover(&doc).is_none(), "no file, no pretence");
        std::fs::write(dir.join(FILE_NAME), template("A")).expect("context");
        assert_eq!(ProjectContext::discover(&doc), Some(dir.join(FILE_NAME)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_writes_the_design_and_the_context_and_no_assets_folder() {
        let dir = std::env::temp_dir().join(format!("design-w-create-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = create(&dir, "Shop").expect("create");
        assert!(paths.design.is_file());
        assert!(paths.context.is_file());
        assert!(!dir.join("assets").exists(), "images live in the .designw file");
        assert!(std::fs::read_to_string(&paths.context).expect("read").contains("# Shop"));
        // The design round-trips as a real document.
        let (loaded, _) = design_w_format::load_file(&paths.design).expect("load");
        assert_eq!(loaded.name, "Shop");
        // Creating twice is refused instead of overwriting.
        assert!(matches!(create(&dir, "Shop"), Err(ProjectError::Exists(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_name_cannot_escape_the_folder() {
        let dir = std::env::temp_dir().join(format!("design-w-badname-{}", std::process::id()));
        for name in ["", "..", "a/b", "a\\b"] {
            assert!(matches!(create(&dir, name), Err(ProjectError::BadName(_))), "{name:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_template_names_the_project_and_has_no_assets_folder() {
        let text = template("Shop");
        assert!(text.contains("# Shop"));
        assert!(text.contains("no assets folder"));
    }
}

#[test]
fn a_context_file_under_the_legacy_name_is_still_found() {
    let dir = std::env::temp_dir().join(format!("design-w-legacy-context-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let doc = dir.join("a.designw");
    std::fs::write(&doc, b"").unwrap();
    std::fs::write(dir.join(LEGACY_FILE_NAME), template("Old project")).expect("context");
    assert_eq!(ProjectContext::discover(&doc), Some(dir.join(LEGACY_FILE_NAME)));
    std::fs::write(dir.join(FILE_NAME), template("New project")).expect("context");
    assert_eq!(ProjectContext::discover(&doc), Some(dir.join(FILE_NAME)), "the current name wins");
    let _ = std::fs::remove_dir_all(&dir);
}
