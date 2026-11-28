//! Document file tools: open, save and export through the file menu commands (R14, R19).
//!
//! These reach outside the document, so a write (save, export) needs the user's confirmation in
//! the call. Opening is a read: it adds a tab and does not discard unsaved work.

use serde_json::{Value, json};

use crate::tools::ToolEnvelope;

use super::{SessionHost, ids_of, missing};

impl SessionHost {
    pub(super) fn open_file(&mut self, args: &Value) -> ToolEnvelope {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return missing("path");
        };
        let envelope = self.run("file.open", &json!({"path": path}));
        if envelope.ok {
            self.note_document_folder();
        }
        envelope.with_hint("read design_context before editing the newly opened document")
    }

    pub(super) fn save_file(&mut self, args: &Value) -> ToolEnvelope {
        if let Some(refusal) = confirmation(args, "a save") {
            return refusal;
        }
        let envelope = match args.get("path").and_then(Value::as_str).filter(|path| !path.trim().is_empty()) {
            Some(path) => self.run("file.saveAs", &json!({"path": path})),
            None => {
                if self.session.ds().ok().is_some_and(|ds| ds.path.is_none()) {
                    return ToolEnvelope::err("invalid_params", "this document has never been saved, so there is no path to save to")
                        .with_hint("pass `path` (and confirm: true) to save the document under a new name");
                }
                self.run("file.save", &json!({}))
            }
        };
        if envelope.ok {
            self.note_document_folder();
        }
        envelope
    }

    pub(super) fn export(&mut self, args: &Value) -> ToolEnvelope {
        let format = args.get("format").and_then(Value::as_str).unwrap_or("png");
        let path = match args.get("path").and_then(Value::as_str).filter(|path| !path.trim().is_empty()) {
            Some(path) => path.to_string(),
            None => match self.default_export_path(format) {
                Some(path) => path,
                None => {
                    return ToolEnvelope::err(
                        "invalid_params",
                        "`path` is required: the document has never been saved, so there is no folder to export into",
                    )
                    .with_hint("save the document first, or ask the user where to write the export, then pass that path with confirm: true");
                }
            },
        };
        if let Some(refusal) = confirmation(args, "an export") {
            return refusal;
        }
        let mut params = json!({
            "format": format,
            "path": path,
        });
        if let Some(ids) = layer_ids(args) {
            params["ids"] = json!(ids);
        }
        for key in ["scale", "size", "quality", "contentsOnly", "includeBoundingBox", "svgOutlineText", "svgIdAttribute", "svgSimplifyStroke"] {
            if let Some(value) = args.get(key).filter(|value| !value.is_null()) {
                params[key] = value.clone();
            }
        }
        self.run("file.export", &params)
    }

    pub(super) fn export_assets(&mut self, args: &Value) -> ToolEnvelope {
        let path = match args.get("path").and_then(Value::as_str).filter(|path| !path.trim().is_empty()) {
            Some(path) => path.to_string(),
            None => match self.default_assets_folder() {
                Some(path) => path,
                None => {
                    return ToolEnvelope::err(
                        "invalid_params",
                        "`path` is required: the document has never been saved, so there is no folder next to it",
                    )
                    .with_hint("save the document first, or pass the folder to write into with confirm: true");
                }
            },
        };
        if let Some(refusal) = confirmation(args, "an asset export") {
            return refusal;
        }
        self.run("file.exportLayers", &json!({"assets": true, "dir": path}))
    }

    /// For an export without a path: the document's own folder and name, with `format`'s extension.
    fn default_export_path(&mut self, format: &str) -> Option<String> {
        let (folder, stem) = self.document_folder_and_stem()?;
        let extension = match format {
            "jpg" | "jpeg" => "jpg",
            "webp" => "webp",
            "svg" => "svg",
            "pdf" => "pdf",
            "xml" => "xml",
            "fig" => "fig",
            _ => "png",
        };
        Some(folder.join(format!("{stem}.{extension}")).to_string_lossy().into_owned())
    }

    fn default_assets_folder(&mut self) -> Option<String> {
        let (folder, stem) = self.document_folder_and_stem()?;
        Some(folder.join(format!("{stem} assets")).to_string_lossy().into_owned())
    }

    fn document_folder_and_stem(&mut self) -> Option<(std::path::PathBuf, String)> {
        let ds = self.session.ds().ok()?;
        let path = std::path::Path::new(ds.path.as_deref()?);
        let folder = path.parent()?.to_path_buf();
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).filter(|stem| !stem.is_empty())?;
        Some((folder, stem))
    }
}

fn confirmation(args: &Value, what: &str) -> Option<ToolEnvelope> {
    if args.get("confirm").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    Some(
        ToolEnvelope::err("confirmation_required", format!("{what} writes outside the document and needs the user's confirmation"))
            .with_hint("ask the user first, then call again with confirm: true (R14)"),
    )
}

/// `node` or `ids` as one id list, preferring an explicit list.
fn layer_ids(args: &Value) -> Option<Vec<design_w_engine::doc::NodeId>> {
    if let Some(ids) = ids_of(args.get("ids")).filter(|ids| !ids.is_empty()) {
        return Some(ids);
    }
    super::id_of(args.get("node")?).map(|id| vec![id])
}
