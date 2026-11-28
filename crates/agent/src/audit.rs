//! A deterministic design audit over the live document (R9).
//!
//! Read-only: it inspects nodes and returns findings with ids, a severity and, where the fix is
//! unambiguous, the name to give a duplicate. Fixes themselves run through the command registry.

use figcraft_doc::{Document, NodeId, NodeKind};
use serde::Serialize;

use figcraft_engine::Session;

/// What part of the document to audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Selection,
    Page,
    Document,
}

impl Scope {
    pub fn parse(text: Option<&str>) -> Result<Self, AuditError> {
        match text.unwrap_or("page").trim().to_ascii_lowercase().as_str() {
            "" | "page" => Ok(Scope::Page),
            "selection" | "selected" => Ok(Scope::Selection),
            "document" | "all" | "file" => Ok(Scope::Document),
            other => Err(AuditError::BadScope(other.to_string())),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Selection => "selection",
            Scope::Page => "page",
            Scope::Document => "document",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    High,
    Medium,
    Low,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Stable code the agent can filter by: `zero_size`, `empty_text`, `off_frame`,
    /// `duplicate_name`, `orphan_instance`, `auto_name`, `tiny_text`.
    pub code: &'static str,
    pub severity: Severity,
    pub node: u64,
    pub name: String,
    pub message: String,
    /// Whether `design_fix` knows a safe, unambiguous repair.
    pub fixable: bool,
    /// For a duplicate name: the unique name to give this layer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Audit {
    pub findings: Vec<Finding>,
}

impl Audit {
    pub fn count(&self, code: &str) -> usize {
        self.findings.iter().filter(|f| f.code == code).count()
    }

    pub fn counts(&self) -> serde_json::Value {
        let mut counts = serde_json::Map::new();
        for code in ["zero_size", "empty_text", "off_frame", "duplicate_name", "orphan_instance", "auto_name", "tiny_text"] {
            let n = self.count(code);
            if n > 0 {
                counts.insert(code.to_string(), serde_json::json!(n));
            }
        }
        serde_json::Value::Object(counts)
    }

    pub fn fixable(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|f| f.fixable)
    }
}

/// Finds the layers worth reporting.
pub fn audit(session: &Session, scope: Scope) -> Result<Audit, AuditError> {
    let doc = session.doc().map_err(|_| AuditError::NoDocument)?;
    let roots: Vec<NodeId> = match scope {
        Scope::Selection => session.selection().to_vec(),
        Scope::Page => vec![session.page().map_err(|_| AuditError::NoDocument)?],
        Scope::Document => doc.ids().collect(),
    };
    let ids = collect(doc, &roots);
    let mut findings = Vec::new();
    for id in &ids {
        let Some(node) = doc.node(*id) else { continue };
        if node.is_page() {
            continue;
        }
        if node.width <= 0.0 || node.height <= 0.0 {
            findings.push(Finding {
                code: "zero_size",
                severity: Severity::High,
                node: id.0,
                name: node.name.clone(),
                message: format!("the layer is {}×{} and draws nothing", node.width, node.height),
                fixable: true,
                fix_name: None,
            });
        }
        if let NodeKind::Text(text) = &node.kind {
            if text.characters.trim().is_empty() {
                findings.push(Finding {
                    code: "empty_text",
                    severity: Severity::Medium,
                    node: id.0,
                    name: node.name.clone(),
                    message: if node.visible {
                        "a visible text layer with no characters".to_string()
                    } else {
                        "a text layer with no characters".to_string()
                    },
                    fixable: true,
                    fix_name: None,
                });
            } else if text.style.font_size < 6.0 {
                findings.push(Finding {
                    code: "tiny_text",
                    severity: Severity::Low,
                    node: id.0,
                    name: node.name.clone(),
                    message: format!("{} pt text is below the 6 pt legibility floor", text.style.font_size),
                    fixable: false,
                    fix_name: None,
                });
            }
        }
        if let NodeKind::Instance { component, .. } = &node.kind
            && !doc.contains(*component)
        {
            findings.push(Finding {
                code: "orphan_instance",
                severity: Severity::High,
                node: id.0,
                name: node.name.clone(),
                message: "the instance's main component no longer exists".to_string(),
                fixable: false,
                fix_name: None,
            });
        }
        if is_auto_name(&node.name) {
            findings.push(Finding {
                code: "auto_name",
                severity: Severity::Low,
                node: id.0,
                name: node.name.clone(),
                message: "the layer still has its generated name".to_string(),
                fixable: false,
                fix_name: None,
            });
        }
        // Entirely outside its frame-like parent: its local rect does not touch (0,0,parent size).
        if let Some(parent_id) = node.parent
            && let Some(parent) = doc.node(parent_id)
            && parent.kind.is_frame_like()
        {
            // The transform holds the child's position in the parent's coordinates.
            let c = node.transform.as_coeffs();
            let (x, y) = (c[4], c[5]);
            if x >= parent.width || y >= parent.height || x + node.width <= 0.0 || y + node.height <= 0.0 {
                findings.push(Finding {
                    code: "off_frame",
                    severity: Severity::Medium,
                    node: id.0,
                    name: node.name.clone(),
                    message: format!("the layer sits outside its parent's {}×{} area", parent.width, parent.height),
                    fixable: false,
                    fix_name: None,
                });
            }
        }
    }
    findings.extend(duplicate_names(doc, &ids));
    Ok(Audit { findings })
}

/// Siblings sharing a name (case-insensitive), flagging the later ones with a unique name.
fn duplicate_names(doc: &Document, ids: &[NodeId]) -> Vec<Finding> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut by_parent: BTreeMap<Option<NodeId>, Vec<&figcraft_doc::Node>> = BTreeMap::new();
    for id in ids {
        if let Some(node) = doc.node(*id) {
            by_parent.entry(node.parent).or_default().push(node);
        }
    }
    let mut findings = Vec::new();
    for siblings in by_parent.values_mut() {
        siblings.sort_by_key(|n| n.id.0);
        let mut taken: BTreeSet<String> = siblings.iter().map(|n| n.name.trim().to_ascii_lowercase()).collect();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for node in siblings {
            let key = node.name.trim().to_ascii_lowercase();
            if key.is_empty() || is_auto_name(&node.name) {
                continue;
            }
            if !seen.insert(key.clone()) {
                let mut n = 2;
                let fix_name = loop {
                    let candidate = format!("{} {n}", node.name.trim());
                    if !taken.contains(&candidate.to_ascii_lowercase()) {
                        break candidate;
                    }
                    n += 1;
                };
                taken.insert(fix_name.to_ascii_lowercase());
                findings.push(Finding {
                    code: "duplicate_name",
                    severity: Severity::Low,
                    node: node.id.0,
                    name: node.name.clone(),
                    message: format!("another sibling is also named {:?}", node.name.trim()),
                    fixable: true,
                    fix_name: Some(fix_name),
                });
            }
        }
    }
    findings
}

/// `Frame 12`, `Rectangle 3`, …: the name the editor generates.
fn is_auto_name(name: &str) -> bool {
    let name = name.trim();
    let Some((word, digits)) = name.rsplit_once(' ') else { return false };
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && matches!(
            word.to_ascii_lowercase().as_str(),
            "frame"
                | "rectangle"
                | "ellipse"
                | "polygon"
                | "star"
                | "line"
                | "arrow"
                | "vector"
                | "text"
                | "group"
                | "component"
                | "section"
                | "image"
                | "slice"
                | "board"
        )
}

/// The audited roots and everything below them, without duplicates.
fn collect(doc: &Document, roots: &[NodeId]) -> Vec<NodeId> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = roots.to_vec();
    while let Some(id) = stack.pop() {
        if !doc.contains(id) || !seen.insert(id) {
            continue;
        }
        out.push(id);
        if let Some(node) = doc.node(id) {
            stack.extend(node.children.iter().copied());
        }
    }
    out
}

/// The repairs `design_fix` can apply without guessing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlannedFixes {
    pub delete: Vec<NodeId>,
    pub rename: Vec<(NodeId, String)>,
}

impl PlannedFixes {
    pub fn len(&self) -> usize {
        self.delete.len() + self.rename.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub fn plan_fixes(findings: &[Finding]) -> PlannedFixes {
    let mut plan = PlannedFixes::default();
    for finding in findings {
        if !finding.fixable {
            continue;
        }
        let id = NodeId(finding.node);
        match finding.code {
            "zero_size" | "empty_text" => plan.delete.push(id),
            "duplicate_name" => {
                if let Some(name) = &finding.fix_name {
                    plan.rename.push((id, name.clone()));
                }
            }
            _ => {}
        }
    }
    plan
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuditError {
    #[error("no document is open")]
    NoDocument,
    #[error("unknown scope {0:?}; use selection, page or document")]
    BadScope(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_engine::Session;
    use serde_json::json;

    fn session_with_problems() -> (Session, u64, u64, u64, u64) {
        let mut s = Session::new();
        let zero = s.execute("node.create", &json!({"type": "rectangle", "width": 0, "height": 0, "name": "Empty"})).expect("zero");
        let zero_id = zero["id"].as_u64().expect("id");
        let text = s.execute("text.create", &json!({"text": "", "name": "Caption"})).expect("text");
        let text_id = text["id"].as_u64().expect("id");
        let a = s.execute("node.create", &json!({"type": "rectangle", "width": 10, "height": 10, "name": "Card"})).expect("a");
        let b = s.execute("node.create", &json!({"type": "rectangle", "width": 10, "height": 10, "name": "Card"})).expect("b");
        (s, zero_id, text_id, a["id"].as_u64().expect("id"), b["id"].as_u64().expect("id"))
    }

    #[test]
    fn it_finds_zero_sizes_empty_text_and_duplicate_names() {
        let (s, zero, text, _, b) = session_with_problems();
        let report = audit(&s, Scope::Page).expect("audit");
        assert_eq!(report.count("zero_size"), 1);
        assert_eq!(report.count("empty_text"), 1);
        assert_eq!(report.count("duplicate_name"), 1);
        let duplicate = report.findings.iter().find(|f| f.code == "duplicate_name").expect("duplicate");
        assert_eq!(duplicate.node, b, "the later sibling is the one renamed");
        assert_eq!(duplicate.fix_name.as_deref(), Some("Card 2"));
        assert!(report.findings.iter().any(|f| f.node == zero));
        assert!(report.findings.iter().any(|f| f.node == text));
    }

    #[test]
    fn a_clean_layer_reports_nothing() {
        let mut s = Session::new();
        s.execute("node.create", &json!({"type": "rectangle", "width": 10, "height": 10, "name": "Card"})).expect("create");
        let report = audit(&s, Scope::Page).expect("audit");
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn an_off_frame_layer_is_reported() {
        // Built through the document API: a command clamps a new child into its parent, and this
        // check is about what is already there.
        let mut doc = figcraft_doc::Document::new("Audit");
        let page = doc.first_page().expect("page");
        let frame = doc.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0).expect("frame");
        doc.create(frame, NodeKind::Rectangle, "Lost", 500.0, 500.0, 10.0, 10.0).expect("child");
        let s = Session::with_document(doc);
        let report = audit(&s, Scope::Page).expect("audit");
        let off = report.findings.iter().find(|f| f.code == "off_frame").expect("off frame");
        assert_eq!(off.name, "Lost");
    }

    #[test]
    fn an_orphaned_instance_is_reported() {
        let mut s = Session::new();
        let source = s.execute("node.create", &json!({"type": "rectangle", "width": 40, "height": 20, "name": "Button"})).expect("source");
        let source_id = source["id"].as_u64().expect("id");
        s.execute("component.create", &json!({"ids": [source_id]})).expect("component");
        let doc = s.doc().unwrap();
        let component_id = doc.ids().find(|id| matches!(doc.node(*id).map(|n| &n.kind), Some(NodeKind::Component { .. }))).expect("a component");
        s.execute("instance.create", &json!({"component": component_id.0, "x": 200, "y": 200})).expect("instance");
        s.doc_mut().unwrap().remove(component_id).expect("remove main");
        let report = audit(&s, Scope::Page).expect("audit");
        assert_eq!(report.count("orphan_instance"), 1);
    }

    #[test]
    fn fixes_delete_the_empty_layers_and_rename_duplicates() {
        let (s, zero, text, _, b) = session_with_problems();
        let report = audit(&s, Scope::Page).expect("audit");
        let plan = plan_fixes(&report.findings);
        assert!(plan.delete.contains(&NodeId(zero)));
        assert!(plan.delete.contains(&NodeId(text)));
        assert!(plan.rename.iter().any(|(id, name)| *id == NodeId(b) && name == "Card 2"));
    }

    #[test]
    fn scope_parsing_is_explicit() {
        assert_eq!(Scope::parse(None), Ok(Scope::Page));
        assert_eq!(Scope::parse(Some("selection")), Ok(Scope::Selection));
        assert_eq!(Scope::parse(Some("document")), Ok(Scope::Document));
        assert!(matches!(Scope::parse(Some("nope")), Err(AuditError::BadScope(_))));
    }
}
