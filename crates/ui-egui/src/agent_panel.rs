//! The agent panel: a prompt, a transcript, Run and Stop (R22).
//!
//! The loop runs on a worker thread; the provider streams into the panel through a channel, and
//! every tool call is sent back to the UI thread and executed there against the app's own Session
//! and command registry. The document therefore stays live and undoable, and the window keeps
//! drawing while the model thinks.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use egui::{RichText, Ui};
use serde_json::Value;

use figcraft_agent::context::{Budget, DesignState};
use figcraft_agent::history::{HistoryRecord, HistoryStore, document_fingerprint};
use figcraft_agent::provider::{EventSink, Message, OpenAiProvider, Profile, Provider, ProviderError, Role, StreamEvent};
use figcraft_agent::run::{AgentLoop, RunConfig, RunOutcome, StopToken, system_with_skills};
use figcraft_agent::settings::AgentSettings;
use figcraft_agent::skills::SkillLibrary;
use figcraft_agent::tools::{HostServices, SessionHost, ToolEnvelope, ToolHost, default_registry};

use crate::{FigApp, Session};

#[derive(Clone)]
struct Line {
    role: String,
    text: String,
}

struct ToolRequest {
    name: String,
    args: Value,
    reply: mpsc::SyncSender<ToolEnvelope>,
}

enum UiEvent {
    Text(String),
    ToolCall { name: String, args: Value },
    ToolResult { name: String, ok: bool, text: String },
    CostApproval { cost: f64 },
    Done { outcome: RunOutcome, added: Vec<Message>, cost: f64, steps: usize },
}

/// What the panel keeps between frames.
pub struct AgentRuntime {
    pub open: bool,
    prompt: String,
    last_prompt: String,
    lines: Vec<Line>,
    status: String,
    running: bool,
    after_tool: bool,
    provider_label: String,
    provider_loaded: bool,
    services: HostServices,
    tool_rx: Option<mpsc::Receiver<ToolRequest>>,
    event_rx: Option<mpsc::Receiver<UiEvent>>,
    stop: Option<StopToken>,
    approval_tx: Option<mpsc::Sender<()>>,
    awaiting_cost: Option<f64>,
    turn_undo: Option<(usize, u64)>,
    state: Arc<Mutex<Option<DesignState>>>,
}

impl Default for AgentRuntime {
    fn default() -> Self {
        Self {
            open: false,
            prompt: String::new(),
            last_prompt: String::new(),
            lines: Vec::new(),
            status: String::new(),
            running: false,
            after_tool: false,
            provider_label: String::new(),
            provider_loaded: false,
            services: HostServices::default(),
            tool_rx: None,
            event_rx: None,
            stop: None,
            approval_tx: None,
            awaiting_cost: None,
            turn_undo: None,
            state: Arc::new(Mutex::new(None)),
        }
    }
}

impl AgentRuntime {
    /// The provider was saved: reload its label next frame.
    pub fn provider_changed(&mut self) {
        self.provider_loaded = false;
    }
}

/// The worker's side of the tool calls: the UI answers each one on its own thread.
struct UiToolHost {
    tool_tx: mpsc::Sender<ToolRequest>,
    event_tx: mpsc::Sender<UiEvent>,
    state: Arc<Mutex<Option<DesignState>>>,
    /// Commands that changed the document, for undoing the whole turn.
    steps: usize,
}

impl ToolHost for UiToolHost {
    fn call(&mut self, name: &str, args: &Value) -> ToolEnvelope {
        let _ = self.event_tx.send(UiEvent::ToolCall { name: name.to_string(), args: args.clone() });
        let (reply, answer) = mpsc::sync_channel(1);
        if self.tool_tx.send(ToolRequest { name: name.to_string(), args: args.clone(), reply }).is_err() {
            return ToolEnvelope::err("no_ui", "the app is not answering tool calls");
        }
        let envelope = match answer.recv_timeout(Duration::from_secs(120)) {
            Ok(envelope) => envelope,
            Err(_) => ToolEnvelope::err("no_ui", "the app did not answer the tool call in time"),
        };
        if envelope.ok && may_mutate(name) {
            self.steps += 1;
        }
        let _ = self.event_tx.send(UiEvent::ToolResult { name: name.to_string(), ok: envelope.ok, text: envelope.to_text() });
        envelope
    }

    fn design_state(&mut self) -> Option<DesignState> {
        self.state.lock().ok().and_then(|state| state.clone())
    }
}

/// Forwards the provider's stream to the panel while the loop gets the same events.
struct TeeProvider<'a> {
    inner: &'a OpenAiProvider,
    tx: mpsc::Sender<UiEvent>,
}

impl Provider for TeeProvider<'_> {
    fn stream(&self, request: &figcraft_agent::provider::ChatRequest, sink: &mut dyn EventSink) -> Result<(), ProviderError> {
        let mut tee = TeeSink { inner: sink, tx: self.tx.clone() };
        self.inner.stream(request, &mut tee)
    }
}

struct TeeSink<'a> {
    inner: &'a mut dyn EventSink,
    tx: mpsc::Sender<UiEvent>,
}

impl EventSink for TeeSink<'_> {
    fn event(&mut self, event: StreamEvent) -> bool {
        if let StreamEvent::Text(text) = &event {
            let _ = self.tx.send(UiEvent::Text(text.clone()));
        }
        self.inner.event(event)
    }

    fn cancelled(&self) -> bool {
        self.inner.cancelled()
    }
}

pub fn show(app: &mut FigApp, ui: &mut Ui) {
    if !app.agent.open {
        return;
    }
    if !app.agent.provider_loaded {
        load_provider(app);
    }
    drain_tools(app);
    drain_events(app);
    let mut run_requested = false;
    let mut undo_requested = 0usize;
    {
        let rt = &mut app.agent;
        ui.horizontal(|ui| {
            ui.strong("Agent");
            if !rt.provider_label.is_empty() {
                ui.label(RichText::new(&rt.provider_label).small().weak());
            }
            if ui.button("Provider settings").clicked() {
                rt.provider_loaded = false;
                crate::dialogs::agent::open(ui.ctx());
            }
            if let Some(cost) = rt.awaiting_cost {
                if ui.button(format!("Approve ${cost:.2}")).clicked() {
                    if let Some(tx) = rt.approval_tx.take() {
                        let _ = tx.send(());
                    }
                    rt.awaiting_cost = None;
                    rt.status = "Working…".into();
                }
                if ui.button("Cancel").clicked() {
                    rt.approval_tx = None;
                    rt.awaiting_cost = None;
                    rt.status = "Cancelled".into();
                }
            } else if rt.running {
                if ui.button("Stop").clicked() {
                    if let Some(stop) = &rt.stop {
                        stop.stop();
                    }
                    rt.status = "Stopping after the current command…".into();
                }
            } else if ui.button("Run").clicked() {
                run_requested = true;
            }
            if !rt.running
                && let Some((steps, revision)) = rt.turn_undo
                && app.session.ds().ok().map(|ds| ds.revision) == Some(revision)
                && ui.button(format!("Undo turn ({steps})")).clicked()
            {
                undo_requested = steps;
            }
        });
        ui.add_space(4.0);
        ui.add(egui::TextEdit::multiline(&mut rt.prompt).desired_rows(2).desired_width(f32::INFINITY).hint_text("What should the agent do?"));
        if !rt.status.is_empty() {
            ui.label(RichText::new(&rt.status).small());
        }
        egui::ScrollArea::vertical().stick_to_bottom(true).max_height(ui.available_height().max(80.0)).show(ui, |ui| {
            for line in &rt.lines {
                let shown: String = line.text.chars().take(4_000).collect();
                let text = RichText::new(format!("{}: {shown}", line.role)).monospace().small();
                ui.label(match line.role.as_str() {
                    "user" => text.strong(),
                    "assistant" => text,
                    _ => text.weak(),
                });
            }
        });
    }
    if undo_requested > 0 {
        app.agent.turn_undo = None;
        for _ in 0..undo_requested {
            let _ = app.run("edit.undo", serde_json::json!({}));
        }
    }
    if run_requested {
        start_run(app);
    }
}

fn load_provider(app: &mut FigApp) {
    let mut label = String::new();
    if let Some(dir) = app.services.config_dir()
        && let Ok(profile) = AgentSettings::load_from(&AgentSettings::path_in(&dir)).active_profile().cloned()
    {
        label = format!("{} · {}", profile.default_model, profile.base_url);
    }
    let rt = &mut app.agent;
    rt.provider_label = label;
    rt.provider_loaded = true;
}

fn drain_tools(app: &mut FigApp) {
    let rt = &mut app.agent;
    if let Ok(mut state) = rt.state.lock() {
        *state = figcraft_agent::tools::design_state(&mut app.session);
    }
    let Some(rx) = rt.tool_rx.take() else {
        return;
    };
    while let Ok(request) = rx.try_recv() {
        let session = std::mem::replace(&mut app.session, Session::empty());
        let services = std::mem::take(&mut rt.services);
        let mut host = SessionHost::from_parts(session, services);
        let envelope = host.call(&request.name, &request.args);
        let (session, services) = host.into_parts();
        app.session = session;
        rt.services = services;
        let _ = request.reply.send(envelope);
    }
    rt.tool_rx = Some(rx);
}

fn drain_events(app: &mut FigApp) {
    let rt = &mut app.agent;
    let Some(rx) = rt.event_rx.take() else {
        return;
    };
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    rt.event_rx = Some(rx);
    for event in events {
        on_event(app, event);
    }
}

fn on_event(app: &mut FigApp, event: UiEvent) {
    match event {
        UiEvent::Text(text) => {
            let rt = &mut app.agent;
            if !rt.after_tool
                && let Some(last) = rt.lines.last_mut()
                && last.role == "assistant"
            {
                last.text.push_str(&text);
                return;
            }
            app.agent.lines.push(Line { role: "assistant".into(), text });
            app.agent.after_tool = false;
        }
        UiEvent::ToolCall { name, args } => {
            let shown: String = args.to_string().chars().take(300).collect();
            app.agent.lines.push(Line { role: "tool".into(), text: format!("→ {name} {shown}") });
            app.agent.after_tool = true;
        }
        UiEvent::ToolResult { name, ok, text } => {
            let shown: String = text.chars().take(1_200).collect();
            let mark = if ok { "✓" } else { "✗" };
            app.agent.lines.push(Line { role: "tool".into(), text: format!("{mark} {name}: {shown}") });
            app.agent.after_tool = true;
        }
        UiEvent::CostApproval { cost } => {
            app.agent.awaiting_cost = Some(cost);
            app.agent.status = format!("This turn reached ${cost:.2}. Approve to continue.");
        }
        UiEvent::Done { outcome, added, cost, steps } => {
            let rt = &mut app.agent;
            rt.running = false;
            rt.stop = None;
            rt.approval_tx = None;
            rt.awaiting_cost = None;
            rt.turn_undo = Some((steps, app.session.ds().ok().map(|ds| ds.revision).unwrap_or(0)));
            rt.tool_rx = None;
            rt.event_rx = None;
            rt.status = format!("{outcome:?}");
            rt.lines = added
                .iter()
                .map(|m| Line {
                    role: m.role.as_str().to_string(),
                    text: if m.role == Role::Tool { m.text.chars().take(1_200).collect() } else { m.text.clone() },
                })
                .filter(|line| !line.text.trim().is_empty())
                .collect();
            let prompt = rt.last_prompt.clone();
            save_history(app, &prompt, &added, &outcome, cost);
        }
    }
}

fn may_mutate(name: &str) -> bool {
    matches!(name, "create_node" | "set_properties" | "delete_nodes" | "batch" | "run_command" | "undo" | "redo")
}

fn save_history(app: &mut FigApp, prompt: &str, added: &[Message], outcome: &RunOutcome, cost: f64) {
    let Some(dir) = app.services.config_dir() else {
        return;
    };
    let Some(path) = app.session.ds().ok().and_then(|ds| ds.path.clone()) else {
        return;
    };
    let fingerprint = app.session.doc().ok().map(document_fingerprint);
    let answer: String = added
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .map(|m| m.text.as_str())
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let record = HistoryRecord::now(prompt, answer).with_messages(added.to_vec()).with_turn(outcome.steps(), cost).with_fingerprint(fingerprint);
    let _ = HistoryStore::new(dir.join("history")).append(std::path::Path::new(&path), &record);
}

fn start_run(app: &mut FigApp) {
    let prompt = app.agent.prompt.trim().to_string();
    if prompt.is_empty() {
        app.agent.status = "Write what the agent should do".into();
        return;
    }
    let Some(dir) = app.services.config_dir() else {
        app.agent.status = "No settings folder is available".into();
        return;
    };
    let settings = AgentSettings::load_from(&AgentSettings::path_in(&dir));
    let Ok(profile) = settings.active_profile().cloned() else {
        app.agent.status = "Save a provider first (Preferences → AI provider and agent…)".into();
        return;
    };
    let path = app.session.ds().ok().and_then(|ds| ds.path.clone());
    let store = HistoryStore::new(dir.join("history"));
    let prior = path.as_ref().map(|path| store.messages(std::path::Path::new(path))).unwrap_or_default();
    let prior_len = prior.len();

    let (tool_tx, tool_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let (approval_tx, approval_rx) = mpsc::channel();
    let state = Arc::new(Mutex::new(None));
    let stop = StopToken::new();
    let worker_prompt = prompt.clone();
    let worker_profile: Profile = profile;
    let worker_state = state.clone();
    let worker_stop = stop.clone();
    let worker_events = event_tx.clone();
    std::thread::spawn(move || {
        let provider = OpenAiProvider::new(worker_profile.base_url.clone(), worker_profile.api_key.clone());
        let tee = TeeProvider { inner: &provider, tx: worker_events.clone() };
        let mut host = UiToolHost { tool_tx, event_tx: worker_events.clone(), state: worker_state, steps: 0 };
        let library = SkillLibrary::embedded();
        let mut system = system_with_skills(&library, &worker_prompt);
        if let Some(path) = &path
            && let Some(file) = figcraft_agent::project::ProjectContext::discover(std::path::Path::new(path))
            && let Ok(context) = figcraft_agent::project::ProjectContext::from_file(&file)
        {
            system.push_str("\n\nPROJECT CONTEXT (DESIGN-S.md; keep it a summary)\n");
            system.push_str(&context.inject());
        }
        let config = RunConfig {
            model: worker_profile.default_model.clone(),
            temperature: worker_profile.temperature,
            max_steps: 40,
            cost_warning_usd: 1.0,
            ..RunConfig::default()
        };
        let budget = Budget::for_window(worker_profile.window());
        let mut agent = AgentLoop::new(&tee, &mut host, default_registry(), system, budget, config);
        agent.set_stop(worker_stop);
        for message in prior {
            agent.transcript_mut().push(message);
        }
        agent.transcript_mut().push(Message::user(worker_prompt));
        let outcome = loop {
            let outcome = agent.run();
            if let RunOutcome::CostApproval { cost_usd, .. } = &outcome {
                let _ = worker_events.send(UiEvent::CostApproval { cost: *cost_usd });
                if approval_rx.recv().is_err() {
                    break outcome;
                }
                agent.approve_cost();
                continue;
            }
            break outcome;
        };
        let added = agent.transcript().messages_from(prior_len);
        let cost = agent.journal().total_cost();
        drop(agent);
        let steps = host.steps;
        let _ = worker_events.send(UiEvent::Done { outcome, added, cost, steps });
    });

    let rt = &mut app.agent;
    rt.services.renderer = Some(Box::new(figcraft_agent::render::render_png));
    rt.running = true;
    rt.after_tool = false;
    rt.status = "Working…".into();
    rt.lines.clear();
    rt.lines.push(Line { role: "user".into(), text: prompt.clone() });
    rt.last_prompt = prompt;
    rt.tool_rx = Some(tool_rx);
    rt.event_rx = Some(event_rx);
    rt.stop = Some(stop);
    rt.approval_tx = Some(approval_tx);
    rt.awaiting_cost = None;
    rt.state = state;
}
