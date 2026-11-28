//! Skill discovery and reading.

use serde_json::{Value, json};

use crate::skills::SkillError;
use crate::tools::ToolEnvelope;

use super::{SessionHost, missing};

impl SessionHost {
    pub(super) fn skill_search(&mut self, args: &Value) -> ToolEnvelope {
        let Some(query) = args.get("query").and_then(Value::as_str).filter(|q| !q.trim().is_empty()) else {
            return missing("query");
        };
        let hits = self.services.skills.search(query);
        if hits.is_empty() {
            return ToolEnvelope::ok(json!([])).with_hint("no skill matches; say so instead of inventing rules");
        }
        let list: Vec<Value> = hits
            .iter()
            .take(10)
            .map(|e| json!({"id": e.id, "name": e.name, "group": e.group, "manual_only": e.manual_only, "description": e.description}))
            .collect();
        ToolEnvelope::ok(json!(list)).with_hint("call skill_read with a name before doing the work it covers")
    }

    pub(super) fn skill_read(&mut self, args: &Value) -> ToolEnvelope {
        let Some(name) = args.get("name").and_then(Value::as_str) else {
            return missing("name");
        };
        let explicit = args.get("explicit").and_then(Value::as_bool).unwrap_or(false);
        match self.services.skills.body(name, explicit) {
            Ok(body) => {
                let chars = body.chars().count();
                let evicted = self.services.loaded.load(name, chars);
                for old in &evicted {
                    self.services.notes.push(format!("unloaded `{old}`"));
                }
                self.services.notes.push(format!("took `{name}`"));
                ToolEnvelope::ok(json!({"name": name, "chars": chars, "body": body}))
            }
            Err(SkillError::ManualOnly(name)) => ToolEnvelope::err("manual_only", format!("{name} is manual-only"))
                .with_hint("tell the user this skill exists and needs their explicit request; do not load it yourself"),
            Err(error) => {
                ToolEnvelope::err("skill_unavailable", error.to_string()).with_hint("use skill_search to find a skill by what the task is about")
            }
        }
    }
}
