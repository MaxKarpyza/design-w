//! Incremental compaction (R4.3).
//!
//! The trigger is computed on the *projected* transcript, not the raw one, so a compacted history
//! does not re-trigger every step. Boundaries are aligned so the tail never starts on a tool
//! result or on an assistant message whose calls would lose their answers.

use super::{Budget, Calibration, Entry, estimate_messages};
use crate::provider::{Message, Role};

/// A saved summary and the message it folds everything up to (inclusive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub up_to_id: u64,
    pub summary: String,
}

/// Where the next compaction cuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compaction {
    /// Index in the entry list where the kept tail starts.
    pub tail_start: usize,
    /// Id of the last entry folded into the summary.
    pub up_to_id: u64,
    /// Id of the first entry kept verbatim.
    pub tail_start_id: u64,
    /// How many entries the summary folds.
    pub folded: usize,
}

/// Holds at most one checkpoint: compaction is incremental, so old summaries are extended rather
/// than recomputed (R4.3).
#[derive(Clone, Debug, Default)]
pub struct Compactor {
    checkpoint: Option<Checkpoint>,
}

impl Compactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn checkpoint(&self) -> Option<&Checkpoint> {
        self.checkpoint.as_ref()
    }

    /// Whether the projection is over the threshold and a boundary exists.
    pub fn should_compact(&self, entries: &[Entry], budget: &Budget, calibration: &Calibration) -> bool {
        self.plan(entries, budget, calibration).is_some()
    }

    /// Plans the next cut, or `None` when the transcript fits.
    pub fn plan(&self, entries: &[Entry], budget: &Budget, calibration: &Calibration) -> Option<Compaction> {
        let start = self.start_index(entries);
        let window = entries.get(start..)?;
        if window.len() <= budget.protected_prefix {
            return None;
        }
        let used = calibration.calibrate(estimate_messages(&window.iter().map(|e| e.message.clone()).collect::<Vec<_>>()));
        if !budget.should_compact(used) {
            return None;
        }
        let tail_budget = budget.tail_tokens();
        let mut tail_start = window.len();
        let mut tail_tokens = 0u64;
        while tail_start > 0 {
            let Some(entry) = window.get(tail_start - 1) else {
                break;
            };
            let tokens = calibration.calibrate(estimate_messages(std::slice::from_ref(&entry.message)));
            if tail_tokens.saturating_add(tokens) > tail_budget && tail_start < window.len() {
                break;
            }
            tail_tokens = tail_tokens.saturating_add(tokens);
            tail_start -= 1;
        }
        // Never fold the protected prefix, and never leave an empty tail.
        let protected = budget.protected_prefix.min(window.len());
        if tail_start < protected {
            tail_start = protected;
        }
        tail_start = align_boundary(window, tail_start);
        if tail_start >= window.len() {
            return None;
        }
        let absolute = start.saturating_add(tail_start);
        let last_folded = entries.get(absolute.checked_sub(1)?)?;
        let first_tail = entries.get(absolute)?;
        Some(Compaction { tail_start: absolute, up_to_id: last_folded.id, tail_start_id: first_tail.id, folded: absolute.saturating_sub(start) })
    }

    /// Saves a summary produced for `plan`. The summary replaces the previous one's content only if
    /// the caller already merged them; this method only moves the checkpoint.
    pub fn apply(&mut self, plan: &Compaction, summary: impl Into<String>) {
        self.checkpoint = Some(Checkpoint { up_to_id: plan.up_to_id, summary: summary.into() });
    }

    /// Appends to the previous summary, the incremental rule (R4.3).
    pub fn merge_summary(previous: Option<&Checkpoint>, addition: &str) -> String {
        match previous {
            Some(cp) if !cp.summary.is_empty() => format!("{}\n{}", cp.summary, addition),
            _ => addition.to_string(),
        }
    }

    /// The projection: the checkpoint summary (if any) followed by the entries after it.
    pub fn project(&self, entries: &[Entry]) -> Vec<Message> {
        let start = self.start_index(entries);
        let mut out = Vec::new();
        if let Some(cp) = &self.checkpoint
            && !cp.summary.is_empty()
        {
            out.push(Message::system(format!("[Earlier conversation summary]\n{}", cp.summary)));
        }
        out.extend(entries.get(start..).unwrap_or(&[]).iter().map(|e| e.message.clone()));
        out
    }

    fn start_index(&self, entries: &[Entry]) -> usize {
        match &self.checkpoint {
            Some(cp) => entries.iter().position(|e| e.id > cp.up_to_id).unwrap_or(entries.len()),
            None => 0,
        }
    }
}

/// Moves a boundary forward until the tail starts at a message that can stand alone.
fn align_boundary(entries: &[Entry], mut index: usize) -> usize {
    while let Some(entry) = entries.get(index) {
        if entry.message.role == Role::Tool {
            index += 1;
            continue;
        }
        if entry.message.is_tool_call_message() {
            // The call is folded; its results must be folded too, or they become orphans.
            index += 1;
            while entries.get(index).is_some_and(|e| e.message.role == Role::Tool) {
                index += 1;
            }
            continue;
        }
        break;
    }
    index
}

/// A deterministic summary for the minimal compaction required by the first build (R24 stage 1).
///
/// It does not pretend to remember details: the document is the durable state, and the agent is
/// told to re-read it. A model-written summary replaces this in stage 2.
pub fn deterministic_summary(folded: &[Entry]) -> String {
    format!(
        "{} earlier transcript entries were folded to save context. They are not reproduced here. The document is the source of truth: re-read it with design_context/inspect_document before editing, and do not assume the folded steps are still accurate.",
        folded.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ToolCall;

    fn call(id: &str) -> ToolCall {
        ToolCall { id: id.into(), name: "get_node".into(), arguments: "{}".into() }
    }

    fn long_history(n: usize) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut id = 0u64;
        let push = |message: Message, entries: &mut Vec<Entry>, id: &mut u64| {
            *id += 1;
            entries.push(Entry { id: *id, message });
        };
        for i in 0..n {
            push(Message::user(format!("request {i} {}", "x".repeat(400))), &mut entries, &mut id);
            let c = call(&format!("c{i}"));
            push(Message::assistant_calls("", vec![c.clone()]), &mut entries, &mut id);
            push(Message::tool_result(&c, "y".repeat(400)), &mut entries, &mut id);
        }
        entries
    }

    #[test]
    fn no_compaction_below_the_threshold() {
        let entries = long_history(2);
        let budget = Budget::for_window(128_000);
        let compactor = Compactor::new();
        assert!(compactor.plan(&entries, &budget, &Calibration::default()).is_none());
    }

    #[test]
    fn compaction_above_the_threshold_keeps_a_tail() {
        let entries = long_history(200);
        let budget = Budget::for_window(2_000);
        let compactor = Compactor::new();
        let plan = compactor.plan(&entries, &budget, &Calibration::default()).expect("compaction");
        assert!(plan.tail_start > 0);
        assert!(plan.tail_start < entries.len());
        assert_eq!(plan.up_to_id, entries[plan.tail_start - 1].id);
    }

    #[test]
    fn the_tail_never_starts_on_a_tool_result_or_a_call() {
        let entries = long_history(200);
        let budget = Budget::for_window(2_000);
        let plan = Compactor::new().plan(&entries, &budget, &Calibration::default()).expect("compaction");
        let first = &entries[plan.tail_start].message;
        assert_ne!(first.role, Role::Tool);
        assert!(!first.is_tool_call_message());
    }

    #[test]
    fn the_projection_starts_with_the_summary_then_the_tail() {
        let entries = long_history(200);
        let budget = Budget::for_window(2_000);
        let mut compactor = Compactor::new();
        let plan = compactor.plan(&entries, &budget, &Calibration::default()).expect("compaction");
        compactor.apply(&plan, deterministic_summary(&entries[..plan.tail_start]));
        let projection = compactor.project(&entries);
        assert_eq!(projection[0].role, Role::System);
        assert!(projection[0].text.contains("Earlier conversation summary"));
        assert_eq!(projection.len(), entries.len() - plan.tail_start + 1);
    }

    #[test]
    fn compaction_is_incremental_and_does_not_retrigger_immediately() {
        let entries = long_history(200);
        let budget = Budget::for_window(2_000);
        let mut compactor = Compactor::new();
        let plan = compactor.plan(&entries, &budget, &Calibration::default()).expect("compaction");
        compactor.apply(&plan, deterministic_summary(&entries[..plan.tail_start]));
        // The tail now fits, so the same history does not compact again.
        assert!(compactor.plan(&entries, &budget, &Calibration::default()).is_none());
    }

    #[test]
    fn summaries_are_merged_not_replaced() {
        let previous = Checkpoint { up_to_id: 5, summary: "first".into() };
        assert_eq!(Compactor::merge_summary(Some(&previous), "second"), "first\nsecond");
    }
}
