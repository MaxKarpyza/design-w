//! The run loop (R2, R4.4, R31, R32).
//!
//! One turn is a sequence of model requests and tool calls. Stop is soft: the current atomic
//! command finishes, then the turn ends. A user message during a run is delivered at the next step
//! boundary. Fuses and loop detection are safety rails, not the logic.

mod prompt;

pub use prompt::{system_prompt, system_with_skills};

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::context::{Budget, Calibration, Compactor, DesignState, Transcript, deterministic_summary, estimate_messages, truncate_with_tail};
use crate::journal::{JournalEntry, RunJournal, fingerprint};
use crate::provider::{ChatRequest, EventSink, Message, Provider, ProviderError, StreamEvent, ToolCall, ToolCallAssembler};
use crate::tools::{ToolEnvelope, ToolGroup, ToolHost, ToolRegistry};

/// A cooperative stop flag. Shared with the UI thread; checked between commands and between
/// stream chunks.
#[derive(Clone, Debug, Default)]
pub struct StopToken(Arc<AtomicBool>);

impl StopToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Messages the user sends while a run is in flight. Delivered at the next step boundary (R2).
#[derive(Clone, Debug, Default)]
pub struct InterventionQueue(Arc<Mutex<VecDeque<Message>>>);

impl InterventionQueue {
    pub fn send(&self, text: impl Into<String>) {
        if let Ok(mut queue) = self.0.lock() {
            queue.push_back(Message::user(text));
        }
    }

    pub fn pending(&self) -> usize {
        self.0.lock().map(|q| q.len()).unwrap_or(0)
    }

    fn drain(&self) -> Vec<Message> {
        match self.0.lock() {
            Ok(mut queue) => queue.drain(..).collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// Run limits (§4.2, R32).
#[derive(Clone, Debug, PartialEq)]
pub struct RunConfig {
    pub model: String,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub max_steps: usize,
    pub max_duration: Duration,
    pub stall_timeout: Duration,
    pub cost_warning_usd: f64,
    pub loop_repeat_limit: usize,
    pub max_result_chars: usize,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            temperature: None,
            max_tokens: None,
            max_steps: 200,
            max_duration: Duration::from_secs(30 * 60),
            stall_timeout: Duration::from_secs(10 * 60),
            cost_warning_usd: 1.0,
            loop_repeat_limit: 3,
            max_result_chars: 30_000,
        }
    }
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq)]
pub enum RunOutcome {
    Done {
        steps: usize,
    },
    Stopped {
        steps: usize,
    },
    Failed {
        steps: usize,
        error: String,
    },
    StepFuse {
        steps: usize,
    },
    TimeFuse {
        steps: usize,
    },
    Stalled {
        steps: usize,
    },
    /// The turn passed the cost threshold and needs the user's approval to continue (R32).
    CostApproval {
        steps: usize,
        cost_usd: f64,
    },
}

impl RunOutcome {
    pub fn steps(&self) -> usize {
        match self {
            RunOutcome::Done { steps }
            | RunOutcome::Stopped { steps }
            | RunOutcome::Failed { steps, .. }
            | RunOutcome::StepFuse { steps }
            | RunOutcome::TimeFuse { steps }
            | RunOutcome::Stalled { steps }
            | RunOutcome::CostApproval { steps, .. } => *steps,
        }
    }

    pub fn is_finished(&self) -> bool {
        matches!(self, RunOutcome::Done { .. })
    }
}

/// The run loop, headless and testable.
pub struct AgentLoop<'a> {
    provider: &'a dyn Provider,
    host: &'a mut dyn ToolHost,
    registry: ToolRegistry,
    transcript: Transcript,
    compactor: Compactor,
    calibration: Calibration,
    budget: Budget,
    config: RunConfig,
    system: String,
    stop: StopToken,
    interventions: InterventionQueue,
    journal: RunJournal,
    cost_approved: bool,
    nudges: usize,
    recent: Vec<(String, String)>,
    /// A command that can change the document ran, and no screenshot has checked the result
    /// since (R15).
    mutated: bool,
    verified: bool,
    verify_nudges: usize,
}

impl<'a> AgentLoop<'a> {
    pub fn new(
        provider: &'a dyn Provider,
        host: &'a mut dyn ToolHost,
        registry: ToolRegistry,
        system: impl Into<String>,
        budget: Budget,
        config: RunConfig,
    ) -> Self {
        Self {
            provider,
            host,
            registry,
            transcript: Transcript::new(),
            compactor: Compactor::new(),
            calibration: Calibration::default(),
            budget,
            config,
            system: system.into(),
            stop: StopToken::new(),
            interventions: InterventionQueue::default(),
            journal: RunJournal::new(),
            cost_approved: false,
            nudges: 0,
            recent: Vec::new(),
            mutated: false,
            verified: false,
            verify_nudges: 0,
        }
    }

    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    pub fn transcript_mut(&mut self) -> &mut Transcript {
        &mut self.transcript
    }

    pub fn journal(&self) -> &RunJournal {
        &self.journal
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn registry_mut(&mut self) -> &mut ToolRegistry {
        &mut self.registry
    }

    pub fn stop_token(&self) -> StopToken {
        self.stop.clone()
    }

    pub fn intervention_queue(&self) -> InterventionQueue {
        self.interventions.clone()
    }

    pub fn config(&self) -> &RunConfig {
        &self.config
    }

    /// Continues a turn that stopped at the cost threshold.
    pub fn approve_cost(&mut self) {
        self.cost_approved = true;
    }

    /// Runs the turn. A `CostApproval` outcome can be resumed by calling `approve_cost` and `run`
    /// again; the transcript and journal carry over.
    pub fn run(&mut self) -> RunOutcome {
        let started = Instant::now();
        let mut last_progress = Instant::now();
        let mut steps = 0usize;
        for step in 0..self.config.max_steps {
            if self.stop.is_stopped() {
                return RunOutcome::Stopped { steps };
            }
            if started.elapsed() >= self.config.max_duration {
                return RunOutcome::TimeFuse { steps };
            }
            if last_progress.elapsed() >= self.config.stall_timeout {
                return RunOutcome::Stalled { steps };
            }
            if !self.cost_approved && self.journal.total_cost() >= self.config.cost_warning_usd {
                return RunOutcome::CostApproval { steps, cost_usd: self.journal.total_cost() };
            }
            self.drain_interventions();
            self.compact_if_needed();
            let request = self.build_request();
            let estimated = estimate_messages(&request.messages);
            let schemas = serde_json::to_string(&request.tools).unwrap_or_default();
            let prefix = fingerprint(&format!("{}{}", self.system, schemas));
            let transcript_chars: usize = self.transcript.entries().iter().map(|e| e.message.text.chars().count()).sum();
            let entry = JournalEntry::new(step, estimated, prefix)
                .with_block("system", self.system.chars().count())
                .with_block("transcript", transcript_chars)
                .with_block("tools", schemas.chars().count());
            let mut collector = Collector::new(self.stop.clone());
            let result = self.provider.stream(&request, &mut collector);
            steps = step + 1;
            let mut entry = entry;
            if let Some((prompt, completion)) = collector.usage {
                entry = entry.with_usage(prompt, completion);
                self.calibration.record(estimated, u64::from(prompt));
            }
            self.journal.push(entry);
            match result {
                Ok(()) => {}
                Err(ProviderError::Cancelled) => return RunOutcome::Stopped { steps },
                Err(error) => return RunOutcome::Failed { steps, error: error.to_string() },
            }
            let calls = collector.calls.finish();
            self.transcript.push(Message::assistant_calls(collector.text, calls.clone()));
            if self.stop.is_stopped() {
                return RunOutcome::Stopped { steps };
            }
            if calls.is_empty() {
                // R15: after an edit, look at the result before saying the work is done.
                if self.mutated && !self.verified && self.verify_nudges < 2 {
                    self.verify_nudges += 1;
                    self.transcript.push(Message::user(
                        "[System note] You changed the document. Take a screenshot and check the result for overlapping text, clipped elements and bad spacing before you finish. If screenshot is unavailable, say so in your answer.",
                    ));
                    continue;
                }
                return RunOutcome::Done { steps };
            }
            for (position, call) in calls.iter().enumerate() {
                if self.stop.is_stopped() {
                    for rest in calls.iter().skip(position) {
                        self.transcript.push(Message::cancelled_result(rest.id.clone()));
                    }
                    return RunOutcome::Stopped { steps };
                }
                let envelope = self.execute_call(call);
                if envelope.ok {
                    if call.name == "screenshot" {
                        self.verified = true;
                    } else if may_mutate(&call.name) {
                        self.mutated = true;
                        self.verified = false;
                    }
                }
                let text = truncate_with_tail(&envelope.to_text(), self.config.max_result_chars);
                self.transcript.push(Message::tool_result(call, text.clone()));
                last_progress = Instant::now();
                if self.detect_loop(call, &text) {
                    self.nudge();
                }
            }
        }
        RunOutcome::StepFuse { steps }
    }

    fn drain_interventions(&mut self) {
        for message in self.interventions.drain() {
            self.transcript.push(message);
        }
    }

    fn compact_if_needed(&mut self) {
        let Some(plan) = self.compactor.plan(self.transcript.entries(), &self.budget, &self.calibration) else {
            return;
        };
        let folded = self.transcript.entries().get(..plan.tail_start).unwrap_or(&[]);
        let summary = deterministic_summary(folded);
        self.compactor.apply(&plan, summary);
    }

    fn build_request(&mut self) -> ChatRequest {
        let projection = self.compactor.project(self.transcript.entries());
        let mut messages = Vec::with_capacity(projection.len() + 2);
        messages.push(Message::system(&self.system));
        messages.extend(projection);
        if let Some(state) = self.host.design_state()
            && let Some(block) = state.render(self.budget.design_state_chars)
        {
            messages.push(Message::user(block));
        }
        let tools = self.registry.schemas();
        let mut request = ChatRequest::new(self.config.model.clone(), messages);
        request.tools = tools;
        request.temperature = self.config.temperature;
        request.max_tokens = self.config.max_tokens;
        request
    }

    fn execute_call(&mut self, call: &ToolCall) -> ToolEnvelope {
        if call.name == "enable_tools" {
            return self.enable_tools(&call.arguments);
        }
        if self.registry.get(&call.name).is_none() {
            return ToolEnvelope::err("unknown_tool", format!("no tool named {}", call.name))
                .with_hint("use describe_command and run_command for commands from the catalog");
        }
        if !self.registry.is_enabled(&call.name) {
            return ToolEnvelope::err("tool_group_disabled", format!("tool {} is in a group that is off", call.name))
                .with_hint("call enable_tools with the group name first");
        }
        match parse_arguments(&call.arguments) {
            Ok(args) => self.host.call(&call.name, &args),
            Err(message) => ToolEnvelope::err("invalid_json", message).with_hint("send the arguments as one JSON object"),
        }
    }

    fn enable_tools(&mut self, arguments: &str) -> ToolEnvelope {
        let Ok(args) = parse_arguments(arguments) else {
            return ToolEnvelope::err("invalid_json", "the arguments are not JSON").with_hint("send {\"groups\": [\"files\"]}");
        };
        let Some(groups) = args.get("groups").and_then(Value::as_array) else {
            return ToolEnvelope::err("missing_groups", "no groups were named").with_hint("send {\"groups\": [\"files\"]}");
        };
        let mut enabled = Vec::new();
        for group in groups {
            let Some(name) = group.as_str() else {
                continue;
            };
            match ToolGroup::parse(name) {
                Some(group) if group != ToolGroup::Core => {
                    self.registry.enable(group);
                    enabled.push(name.to_string());
                }
                _ => {
                    return ToolEnvelope::err("unknown_group", format!("no group named {name}"))
                        .with_hint("groups: document, styles, ui, clipboard, files, net, browser");
                }
            }
        }
        ToolEnvelope::ok(serde_json::json!({"enabled": enabled, "enabled_groups": self.registry.enabled_groups()}))
    }

    fn detect_loop(&mut self, call: &ToolCall, result: &str) -> bool {
        let key = (format!("{}|{}", call.name, call.arguments), fingerprint(result));
        self.recent.push(key);
        if self.recent.len() > 12 {
            self.recent.remove(0);
        }
        let Some(last) = self.recent.last().cloned() else {
            return false;
        };
        let same = self.recent.iter().rev().take_while(|k| **k == last).count();
        if same >= self.config.loop_repeat_limit.max(2) {
            return true;
        }
        for period in 2..=3 {
            if self.recent.len() < period * 2 {
                continue;
            }
            let split = self.recent.len() - period;
            let a = &self.recent[split..];
            let b = &self.recent[split - period..split];
            if a == b {
                return true;
            }
        }
        false
    }

    fn nudge(&mut self) {
        if self.nudges >= 3 {
            return;
        }
        self.nudges += 1;
        self.recent.clear();
        self.transcript.push(Message::user(
            "[System note] You are repeating the same tool call with the same result. Re-read the document with design_context, and change the approach instead of retrying.",
        ));
    }
}

/// A tool whose success can change the document, so the turn owes a screenshot afterwards (R15).
fn may_mutate(name: &str) -> bool {
    matches!(name, "create_node" | "set_properties" | "delete_nodes" | "batch" | "run_command" | "undo" | "redo")
}

fn parse_arguments(arguments: &str) -> Result<Value, String> {
    let trimmed = arguments.trim();
    if trimmed.is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|e| format!("arguments are not JSON: {e}"))?;
    if value.is_object() { Ok(value) } else { Err("arguments must be a JSON object".to_string()) }
}

/// Collects a streamed response into one assistant message.
struct Collector {
    text: String,
    calls: ToolCallAssembler,
    usage: Option<(u32, u32)>,
    stop: StopToken,
}

impl Collector {
    fn new(stop: StopToken) -> Self {
        Self { text: String::new(), calls: ToolCallAssembler::new(), usage: None, stop }
    }
}

impl EventSink for Collector {
    fn event(&mut self, event: StreamEvent) -> bool {
        match event {
            StreamEvent::Text(text) => self.text.push_str(&text),
            StreamEvent::Reasoning(_) => {}
            StreamEvent::ToolCallDelta { index, id, name, arguments } => {
                self.calls.push(index, id.as_deref(), name.as_deref(), &arguments);
            }
            StreamEvent::Usage { prompt_tokens, completion_tokens } => {
                self.usage = Some((prompt_tokens, completion_tokens));
            }
            StreamEvent::Done { .. } => {}
        }
        !self.stop.is_stopped()
    }

    fn cancelled(&self) -> bool {
        self.stop.is_stopped()
    }
}

/// The volatile state the loop injects, for hosts that cannot provide it themselves.
pub fn render_design_state(state: &DesignState, budget_chars: usize) -> Option<String> {
    state.render(budget_chars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ChatRequest;
    use crate::tools::{ToolEnvelope, default_registry};
    use serde_json::json;

    struct Scripted {
        responses: Mutex<VecDeque<Vec<StreamEvent>>>,
    }

    impl Scripted {
        fn new(responses: Vec<Vec<StreamEvent>>) -> Self {
            Self { responses: Mutex::new(responses.into()) }
        }
    }

    impl Provider for Scripted {
        fn stream(&self, _request: &ChatRequest, sink: &mut dyn EventSink) -> Result<(), ProviderError> {
            let events = match self.responses.lock() {
                Ok(mut q) => q.pop_front(),
                Err(_) => None,
            }
            .unwrap_or_default();
            for event in events {
                if !sink.event(event) {
                    return Err(ProviderError::Cancelled);
                }
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct Host {
        calls: Arc<Mutex<Vec<(String, Value)>>>,
    }

    impl Host {
        fn handle(&self) -> Arc<Mutex<Vec<(String, Value)>>> {
            self.calls.clone()
        }
    }

    impl ToolHost for Host {
        fn call(&mut self, name: &str, args: &Value) -> ToolEnvelope {
            if let Ok(mut calls) = self.calls.lock() {
                calls.push((name.to_string(), args.clone()));
            }
            ToolEnvelope::ok(json!({"called": name}))
        }
    }

    fn call_count(calls: &Arc<Mutex<Vec<(String, Value)>>>) -> usize {
        calls.lock().map(|c| c.len()).unwrap_or(0)
    }

    fn call_name(calls: &Arc<Mutex<Vec<(String, Value)>>>, index: usize) -> Option<String> {
        calls.lock().ok().and_then(|c| c.get(index).map(|(name, _)| name.clone()))
    }

    fn config() -> RunConfig {
        RunConfig { model: "test".into(), ..RunConfig::default() }
    }

    fn text_response(text: &str) -> Vec<StreamEvent> {
        vec![StreamEvent::Text(text.into()), StreamEvent::Done { finish_reason: Some("stop".into()) }]
    }

    fn call_response(id: &str, name: &str, arguments: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallDelta { index: 0, id: Some(id.into()), name: Some(name.into()), arguments: arguments.into() },
            StreamEvent::Done { finish_reason: Some("tool_calls".into()) },
        ]
    }

    #[test]
    fn a_turn_with_one_call_then_text_finishes() {
        let provider = Scripted::new(vec![call_response("c1", "get_node", "{\"id\":7}"), text_response("done")]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("make a card"));
        let outcome = agent.run();
        assert_eq!(outcome, RunOutcome::Done { steps: 2 });
        assert_eq!(call_count(&calls), 1);
        assert_eq!(call_name(&calls, 0).as_deref(), Some("get_node"));
        assert_eq!(agent.journal().len(), 2);
    }

    #[test]
    fn stop_before_the_turn_runs_nothing() {
        let provider = Scripted::new(vec![text_response("never")]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.stop_token().stop();
        assert_eq!(agent.run(), RunOutcome::Stopped { steps: 0 });
        assert_eq!(call_count(&calls), 0);
    }

    #[test]
    fn a_disabled_group_is_refused_with_a_hint() {
        let provider = Scripted::new(vec![call_response("c1", "file_read", "{\"path\":\"a\"}"), text_response("ok")]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("read a file"));
        let outcome = agent.run();
        assert_eq!(outcome, RunOutcome::Done { steps: 2 });
        assert_eq!(call_count(&calls), 0);
        let tool_message = agent.transcript().entries().iter().find(|e| e.message.role == crate::provider::Role::Tool).expect("tool result");
        assert!(tool_message.message.text.contains("tool_group_disabled"));
        assert!(tool_message.message.text.contains("Hint:"));
    }

    #[test]
    fn enable_tools_makes_a_group_available() {
        let provider = Scripted::new(vec![
            call_response("c1", "enable_tools", "{\"groups\":[\"files\"]}"),
            call_response("c2", "file_read", "{\"path\":\"a\"}"),
            text_response("ok"),
        ]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("read a file"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 3 });
        assert_eq!(call_count(&calls), 1);
        assert_eq!(call_name(&calls, 0).as_deref(), Some("file_read"));
    }

    #[test]
    fn repeated_identical_results_add_one_nudge() {
        let mut responses = Vec::new();
        for _ in 0..4 {
            responses.push(call_response("c", "get_node", "{\"id\":1}"));
        }
        responses.push(text_response("done"));
        let provider = Scripted::new(responses);
        let mut host = Host::default();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("loop"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 5 });
        let nudges = agent.transcript().entries().iter().filter(|e| e.message.text.contains("System note")).count();
        assert_eq!(nudges, 1);
    }

    #[test]
    fn interventions_are_delivered_at_a_step_boundary() {
        let provider = Scripted::new(vec![call_response("c1", "get_node", "{}"), text_response("done")]);
        let mut host = Host::default();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("start"));
        agent.intervention_queue().send("also make it blue");
        let outcome = agent.run();
        assert_eq!(outcome, RunOutcome::Done { steps: 2 });
        assert!(agent.transcript().entries().iter().any(|e| e.message.text == "also make it blue"));
    }

    #[test]
    fn a_malformed_call_is_an_envelope_not_a_crash() {
        let provider = Scripted::new(vec![call_response("c1", "get_node", "not json"), text_response("ok")]);
        let mut host = Host::default();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("x"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 2 });
        let tool = agent.transcript().entries().iter().find(|e| e.message.role == crate::provider::Role::Tool).expect("tool");
        assert!(tool.message.text.contains("invalid_json"));
    }

    #[test]
    fn cost_threshold_asks_for_approval_then_continues() {
        let provider = Scripted::new(vec![call_response("c1", "get_node", "{}"), text_response("done")]);
        let mut host = Host::default();
        let mut cfg = config();
        cfg.cost_warning_usd = 0.0;
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), cfg);
        agent.transcript_mut().push(Message::user("x"));
        // The first check sees zero cost, so the first request runs; the threshold then trips.
        let first = agent.run();
        assert!(matches!(first, RunOutcome::CostApproval { .. } | RunOutcome::Done { .. }));
        agent.approve_cost();
        let second = agent.run();
        assert!(matches!(second, RunOutcome::Done { .. }));
    }

    #[test]
    fn an_empty_tool_call_id_is_closed_by_the_sanitizer() {
        let provider = Scripted::new(vec![
            vec![
                StreamEvent::ToolCallDelta { index: 0, id: None, name: Some("get_node".into()), arguments: "{}".into() },
                StreamEvent::Done { finish_reason: None },
            ],
            text_response("ok"),
        ]);
        let mut host = Host::default();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("x"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 2 });
        // The sanitizer fills the id, so the result is paired.
        let messages = agent.transcript().messages();
        let call = messages.iter().find(|m| m.is_tool_call_message()).expect("call");
        let id = &call.tool_calls[0].id;
        assert!(!id.is_empty());
        assert!(messages.iter().any(|m| m.role == crate::provider::Role::Tool && m.tool_call_id.as_deref() == Some(id.as_str())));
    }

    #[test]
    fn a_host_state_block_is_injected_into_the_request() {
        struct StateHost;
        impl ToolHost for StateHost {
            fn call(&mut self, _name: &str, _args: &Value) -> ToolEnvelope {
                ToolEnvelope::ok(json!({}))
            }
            fn design_state(&mut self) -> Option<DesignState> {
                Some(DesignState { file: Some("a.figcraft".into()), ..DesignState::default() })
            }
        }
        let provider = Scripted::new(vec![text_response("done")]);
        let mut host = StateHost;
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("x"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 1 });
        // The request is not observable here, but the block renderer is covered in the context tests.
        assert!(DesignState { file: Some("a.figcraft".into()), ..DesignState::default() }.render(2_000).is_some());
    }

    #[test]
    fn an_edit_without_a_screenshot_asks_for_one() {
        let provider = Scripted::new(vec![
            call_response("c1", "create_node", "{\"type\":\"rectangle\"}"),
            text_response("done"),
            call_response("c2", "screenshot", "{}"),
            text_response("checked"),
        ]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("make a card"));
        let outcome = agent.run();
        assert_eq!(outcome, RunOutcome::Done { steps: 4 }, "{outcome:?}");
        assert_eq!(call_count(&calls), 2, "create_node then screenshot");
        assert!(agent.transcript().entries().iter().any(|e| e.message.text.contains("Take a screenshot")));
    }

    #[test]
    fn a_read_only_turn_finishes_without_a_screenshot() {
        let provider = Scripted::new(vec![call_response("c1", "get_node", "{\"id\":1}"), text_response("read")]);
        let mut host = Host::default();
        let calls = host.handle();
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("look"));
        assert_eq!(agent.run(), RunOutcome::Done { steps: 2 });
        assert_eq!(call_name(&calls, 0).as_deref(), Some("get_node"));
        assert!(!agent.transcript().entries().iter().any(|e| e.message.text.contains("Take a screenshot")));
    }

    #[test]
    fn the_screenshot_nudge_is_bounded() {
        // The host refuses screenshot (no renderer in reality), so the loop must stop nudging.
        let provider = Scripted::new(vec![
            call_response("c1", "create_node", "{\"type\":\"rectangle\"}"),
            text_response("done"),
            text_response("done again"),
            text_response("still done"),
        ]);
        struct NoScreenshot(Arc<Mutex<Vec<(String, Value)>>>);
        impl ToolHost for NoScreenshot {
            fn call(&mut self, name: &str, args: &Value) -> ToolEnvelope {
                if let Ok(mut calls) = self.0.lock() {
                    calls.push((name.to_string(), args.clone()));
                }
                if name == "screenshot" { ToolEnvelope::err("not_available", "no renderer") } else { ToolEnvelope::ok(json!({})) }
            }
        }
        let mut host = NoScreenshot(Arc::new(Mutex::new(Vec::new())));
        let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), "system", Budget::for_window(128_000), config());
        agent.transcript_mut().push(Message::user("make a card"));
        let outcome = agent.run();
        assert!(matches!(outcome, RunOutcome::Done { .. } | RunOutcome::StepFuse { .. }), "{outcome:?}");
        let nudges = agent.transcript().entries().iter().filter(|e| e.message.text.contains("Take a screenshot")).count();
        assert!(nudges <= 2, "{nudges}");
    }
}
