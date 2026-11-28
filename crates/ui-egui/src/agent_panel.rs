//! The agent panel: a prompt, a transcript, Run and Stop (R22).
//!
//! The loop runs on a worker thread; the provider streams into the panel through a channel, and
//! every tool call is sent back to the UI thread and executed there against the app's own Session
//! and command registry. The document therefore stays live and undoable, and the window keeps
//! drawing while the model thinks.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use egui::RichText;
use serde_json::Value;

use figcraft_agent::attachments::{Attachment, AttachmentError, AttachmentKind, Attachments, format_bytes, kind_for_path};
use figcraft_agent::context::{Budget, DesignState};
use figcraft_agent::history::{HistoryRecord, HistoryStore, document_fingerprint};
use figcraft_agent::provider::{EventSink, Message, OpenAiProvider, Profile, Provider, ProviderError, Role, StreamEvent};
use figcraft_agent::run::{AgentLoop, RunConfig, RunOutcome, StopToken, system_with_skills};
use figcraft_agent::settings::AgentSettings;
use figcraft_agent::skills::SkillLibrary;
use figcraft_agent::tools::{HostServices, SessionHost, ToolEnvelope, ToolHost, default_registry};

use crate::i18n::{tr, trf};
use crate::{FigApp, Session, a11y};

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

/// A saved conversation found under another path for the same document (R11).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryOffer {
    /// The document open now.
    pub(crate) current: PathBuf,
    /// The path the conversation was saved under.
    pub(crate) old: PathBuf,
    /// The document fingerprint both paths share.
    pub(crate) fingerprint: String,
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
    attachments: Attachments,
    attachment_message: String,
    attachment_is_error: bool,
    /// The conversation found under another path, while the banner offers it.
    history_offer: Option<HistoryOffer>,
    /// The path, revision and fingerprint the offer was looked up for (no lookup every frame).
    history_checked: Option<(PathBuf, u64, String)>,
    /// A dismissed offer: the path and fingerprint it was dismissed for.
    history_dismissed: Option<(PathBuf, String)>,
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
            attachments: Attachments::new(),
            attachment_message: String::new(),
            attachment_is_error: false,
            history_offer: None,
            history_checked: None,
            history_dismissed: None,
        }
    }
}

impl AgentRuntime {
    /// The provider was saved: reload its label next frame.
    pub fn provider_changed(&mut self) {
        self.provider_loaded = false;
    }

    /// Adds an attachment in a UI test without running a dialog.
    #[cfg(test)]
    pub(crate) fn test_attach(&mut self, attachment: Attachment) {
        self.attachments.add(attachment);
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

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    if !app.agent.open {
        return;
    }
    if !app.agent.provider_loaded {
        load_provider(app);
    }
    drain_tools(app);
    drain_events(app);
    refresh_history_offer(app);
    let mut run_requested = false;
    let mut undo_requested = 0usize;
    let mut attach_requested = false;
    let mut paste_requested = false;
    let mut continue_history = false;
    let mut dismiss_history = false;
    let screen = ctx.content_rect();
    let default_pos = egui::pos2((screen.right() - 600.0).max(screen.left() + 8.0), (screen.bottom() - 540.0).max(screen.top() + 8.0));
    let mut window_open = true;
    egui::Window::new(tr("Agent"))
        .id(egui::Id::unique("agent_window"))
        .open(&mut window_open)
        .resizable(true)
        .default_size(egui::vec2(560.0, 460.0))
        .default_pos(default_pos)
        .min_width(380.0)
        .min_height(260.0)
        .show(ctx, |ui| {
            let rt = &mut app.agent;
            a11y::container(ui, egui::accesskit::Role::Pane, tr("Agent"));
            ui.horizontal(|ui| {
                ui.strong(tr("Agent"));
                if !rt.provider_label.is_empty() {
                    ui.label(RichText::new(&rt.provider_label).small().weak());
                }
                let settings = ui.button(tr("Provider settings"));
                a11y::named_button(&settings, tr("Provider settings"));
                if settings.clicked() {
                    rt.provider_loaded = false;
                    crate::dialogs::agent::open(ui.ctx());
                }
                if let Some(cost) = rt.awaiting_cost {
                    let approve = ui.button(format!("Approve ${cost:.2}"));
                    a11y::named_button(&approve, &format!("Approve ${cost:.2}"));
                    if approve.clicked() {
                        if let Some(tx) = rt.approval_tx.take() {
                            let _ = tx.send(());
                        }
                        rt.awaiting_cost = None;
                        rt.status = "Working…".into();
                    }
                    let cancel = ui.button(tr("Cancel"));
                    a11y::named_button(&cancel, tr("Cancel"));
                    if cancel.clicked() {
                        rt.approval_tx = None;
                        rt.awaiting_cost = None;
                        rt.status = "Cancelled".into();
                    }
                } else if rt.running {
                    let stop = ui.button("Stop");
                    a11y::named_button(&stop, "Stop");
                    if stop.clicked() {
                        if let Some(stop) = &rt.stop {
                            stop.stop();
                        }
                        rt.status = "Stopping after the current command…".into();
                    }
                } else {
                    let run = ui.button("Run");
                    a11y::named_button(&run, "Run");
                    if run.clicked() {
                        run_requested = true;
                    }
                }
                if !rt.running
                    && let Some((steps, revision)) = rt.turn_undo
                    && app.session.ds().ok().map(|ds| ds.revision) == Some(revision)
                {
                    let undo = ui.button(format!("Undo turn ({steps})"));
                    a11y::named_button(&undo, &format!("Undo turn ({steps})"));
                    if undo.clicked() {
                        undo_requested = steps;
                    }
                }
            });
            if let Some(offer) = rt.history_offer.clone() {
                let old = offer.old.display().to_string();
                let text = trf("Conversation history for this file was found under {path}. Continue it?", &[("path", &old)]);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(text).small());
                    let cont = ui.button(tr("Continue"));
                    a11y::named_button(&cont, tr("Continue"));
                    if cont.clicked() {
                        continue_history = true;
                    }
                    let fresh = ui.button(tr("Start fresh"));
                    a11y::named_button(&fresh, tr("Start fresh"));
                    if fresh.clicked() {
                        dismiss_history = true;
                    }
                });
            }
            ui.add_enabled_ui(!rt.running, |ui| {
                ui.horizontal(|ui| {
                    let attach = ui.button(tr("Attach files"));
                    a11y::button(&attach, tr("Add files to the prompt"));
                    if attach.clicked() {
                        attach_requested = true;
                    }
                    let paste = ui.button(tr("Paste image"));
                    a11y::button(&paste, tr("Paste an image from the clipboard"));
                    if paste.clicked() {
                        paste_requested = true;
                    }
                    if !rt.attachments.is_empty() {
                        ui.label(RichText::new(tr("Attachments")).small().weak());
                    }
                });
            });
            if !rt.attachments.is_empty() {
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for (index, attachment) in rt.attachments.items().iter().enumerate() {
                        let label = format!("{} · {} · {}", attachment.name, attachment_type_label(attachment.kind), format_bytes(attachment.size));
                        let chip = ui.label(RichText::new(&label).small());
                        chip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
                        if attachment.truncated {
                            ui.label(RichText::new(tr("Text truncated")).small().weak());
                        }
                        let response = ui.small_button("×");
                        a11y::button(&response, &trf("Remove {name}", &[("name", &attachment.name)]));
                        if response.clicked() {
                            remove = Some(index);
                        }
                    }
                });
                if let Some(index) = remove {
                    rt.attachments.remove(index);
                }
                if rt.attachments.text_over_budget() {
                    ui.label(RichText::new(tr("Attachment text is capped at 10 MB per turn; text past the cap is left out.")).small().weak());
                }
            }
            if !rt.attachment_message.is_empty() {
                // The error is in the words, not only in the colour.
                let text = if rt.attachment_is_error {
                    trf("Error: {message}", &[("message", &rt.attachment_message)])
                } else {
                    rt.attachment_message.clone()
                };
                let shown = RichText::new(&text).small();
                let response = ui.label(if rt.attachment_is_error { shown.color(ui.visuals().error_fg_color) } else { shown.weak() });
                a11y::status(&response, &text, tr("Attachment status"));
            }
            ui.add_space(4.0);
            let prompt = ui.add(
                egui::TextEdit::multiline(&mut rt.prompt).desired_rows(2).desired_width(f32::INFINITY).hint_text(tr("What should the agent do?")),
            );
            a11y::text(&prompt, tr("Prompt"), &rt.prompt);
            if !rt.status.is_empty() {
                let status = ui.label(RichText::new(&rt.status).small());
                a11y::status(&status, &rt.status, tr("Agent status"));
            }
            ui.scope(|ui| {
                a11y::container(ui, egui::accesskit::Role::Region, tr("Conversation"));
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
            });
        });
    if !window_open {
        app.agent.open = false;
    }
    if continue_history {
        adopt_history(app);
    }
    if dismiss_history {
        dismiss_history_offer(app);
    }
    if attach_requested {
        app.pick_open(tr("Attach files"), ATTACH_EXTENSIONS, apply_attachment_path);
    }
    if paste_requested {
        attach_clipboard(app);
    }
    if app.agent.running {
        egui::Area::new(egui::Id::unique("agent_presence"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-18.0, 56.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0));
                            ui.label("Agent is working…");
                        });
                    });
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

const ATTACH_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "pdf", "docx"];

/// The active profile, loaded when a file is attached or a turn starts.
fn active_profile(app: &FigApp) -> Option<Profile> {
    let dir = app.services.config_dir()?;
    AgentSettings::load_from(&AgentSettings::path_in(&dir)).active_profile().cloned().ok()
}

/// The panel's name for an attachment's type (the agent keeps the English label for the prompt).
fn attachment_type_label(kind: AttachmentKind) -> &'static str {
    match kind {
        AttachmentKind::Image("image/png") => tr("PNG image"),
        AttachmentKind::Image("image/jpeg") => tr("JPEG image"),
        AttachmentKind::Image("image/webp") => tr("WebP image"),
        AttachmentKind::Image("image/gif") => tr("GIF image"),
        AttachmentKind::Image(_) => tr("Image"),
        AttachmentKind::Pdf => tr("PDF document"),
        AttachmentKind::Docx => tr("Word document"),
    }
}

/// Reads one file the user picked. The picker is the user's consent: its folder joins the agent's
/// allowed folders, so the chosen path is inside the same roots the file tools use (R27.3).
fn apply_attachment_path(app: &mut FigApp, path: PathBuf) {
    let profile = active_profile(app);
    if kind_for_path(&path).is_some_and(AttachmentKind::is_image) {
        match &profile {
            None => {
                set_attachment_message(app, tr("Save a provider before attaching images.").to_string(), true);
                return;
            }
            Some(profile) if !profile.supports_vision => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                set_attachment_message(app, attachment_error_text(&AttachmentError::VisionRequired { name }), true);
                return;
            }
            Some(_) => {}
        }
    }
    if let Some(parent) = path.parent() {
        app.agent.services.files.roots.add_user_folder(parent);
    }
    let vision = profile.is_some_and(|profile| profile.supports_vision);
    match Attachment::from_path(&path, vision) {
        Ok(attachment) => {
            let name = attachment.name.clone();
            app.agent.attachments.add(attachment);
            set_attachment_message(app, trf("Attached {name}.", &[("name", &name)]), false);
        }
        Err(error) => set_attachment_message(app, attachment_error_text(&error), true),
    }
}

/// Pastes an image from the system clipboard, where the platform offers one.
fn attach_clipboard(app: &mut FigApp) {
    let Some(profile) = active_profile(app) else {
        set_attachment_message(app, tr("Save a provider before attaching images.").to_string(), true);
        return;
    };
    if !profile.supports_vision {
        set_attachment_message(app, attachment_error_text(&AttachmentError::VisionRequired { name: "Pasted image.png".into() }), true);
        return;
    }
    if let Some(path) = app.services.clipboard_image_file() {
        apply_attachment_path(app, path);
        return;
    }
    let Some(bytes) = clipboard_png(app) else {
        set_attachment_message(app, tr("The clipboard has no image.").to_string(), true);
        return;
    };
    match Attachment::from_bytes("Pasted image.png", AttachmentKind::Image("image/png"), bytes, true) {
        Ok(attachment) => {
            let name = attachment.name.clone();
            app.agent.attachments.add(attachment);
            set_attachment_message(app, trf("Attached {name}.", &[("name", &name)]), false);
        }
        Err(error) => set_attachment_message(app, attachment_error_text(&error), true),
    }
}

fn clipboard_png(app: &mut FigApp) -> Option<Vec<u8>> {
    if let Some(png) = app.services.clipboard_get_png() {
        return Some(png);
    }
    let (w, h, rgba) = app.services.clipboard_get_image()?;
    let image = image::RgbaImage::from_raw(w, h, rgba)?;
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn set_attachment_message(app: &mut FigApp, message: String, error: bool) {
    app.agent.attachment_message = message;
    app.agent.attachment_is_error = error;
}

/// The refusal sentence for an attachment, in the UI language.
fn attachment_error_text(error: &AttachmentError) -> String {
    match error {
        AttachmentError::Unsupported { name } => {
            trf("{name} is not a supported attachment. Attach a PNG, JPEG, WebP, GIF, PDF or DOCX file.", &[("name", name)])
        }
        AttachmentError::TooLarge { name, .. } => trf("{name} is larger than 25 MB; attach a smaller file.", &[("name", name)]),
        AttachmentError::VisionRequired { name } => {
            trf("{name} is an image, but the model does not accept images. Turn on \"Model accepts images\" in Provider settings.", &[("name", name)])
        }
        AttachmentError::Empty { name } => trf("{name} is empty.", &[("name", name)]),
        AttachmentError::ReadFailed { name } => trf("Couldn't read {name}.", &[("name", name)]),
        AttachmentError::NoText { name, .. } => trf("{name} has no extractable text. If it is a scan, attach it as an image.", &[("name", name)]),
        AttachmentError::ExtractFailed { name, .. } => trf("Couldn't read the text in {name}.", &[("name", name)]),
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
            // The turn is over: the bytes go, the history keeps the names, types and text (R27.1).
            rt.attachments.clear();
            rt.attachment_message.clear();
            rt.attachment_is_error = false;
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

/// The open document's path and revision, when it has a path (an unsaved document has none).
fn current_document(app: &FigApp) -> Option<(PathBuf, u64)> {
    let ds = app.session.ds().ok()?;
    let path = ds.path.clone()?;
    Some((PathBuf::from(path), ds.revision))
}

/// The document's node-id fingerprint, computed only when the document changed.
fn fingerprint_now(app: &FigApp) -> Option<String> {
    let ds = app.session.ds().ok()?;
    Some(document_fingerprint(ds.doc.as_ref()))
}

/// A conversation saved under another path for the same document (R11), unless the document has
/// its own history, the fingerprints differ, or the offer was dismissed.
pub(crate) fn find_history_offer(store: &HistoryStore, current: &Path, fingerprint: &str, dismissed: Option<(&Path, &str)>) -> Option<HistoryOffer> {
    if dismissed.is_some_and(|(path, fp)| path == current && fp == fingerprint) {
        return None;
    }
    if !store.load(current).is_empty() {
        return None;
    }
    let (old, file) = store.find_by_fingerprint(fingerprint)?;
    // The current document's own file can never be the one to adopt.
    if store.file_for(current) == file {
        return None;
    }
    Some(HistoryOffer { current: current.to_path_buf(), old, fingerprint: fingerprint.to_string() })
}

/// Looks for an offered conversation when the panel opens or the document changes. The lookup
/// runs once per path and fingerprint, so a dismissal (or an empty result) is not recomputed
/// every frame.
fn refresh_history_offer(app: &mut FigApp) {
    let Some((path, revision)) = current_document(app) else {
        app.agent.history_offer = None;
        app.agent.history_checked = None;
        return;
    };
    if app.agent.history_checked.as_ref().is_some_and(|(p, r, _)| p == &path && *r == revision) {
        return;
    }
    let Some(fingerprint) = fingerprint_now(app) else {
        app.agent.history_offer = None;
        return;
    };
    app.agent.history_checked = Some((path.clone(), revision, fingerprint.clone()));
    app.agent.history_offer = None;
    let Some(dir) = app.services.config_dir() else {
        return;
    };
    let store = HistoryStore::new(dir.join("history"));
    let dismissed = app.agent.history_dismissed.clone();
    let dismissed = dismissed.as_ref().map(|(path, fp)| (path.as_path(), fp.as_str()));
    app.agent.history_offer = find_history_offer(&store, &path, &fingerprint, dismissed);
}

/// Continue: the old conversation's records join the current document's history, so the next Run
/// seeds them as usual.
fn adopt_history(app: &mut FigApp) {
    let Some(offer) = app.agent.history_offer.clone() else {
        return;
    };
    let Some(dir) = app.services.config_dir() else {
        app.agent.status = "No settings folder is available".into();
        return;
    };
    let store = HistoryStore::new(dir.join("history"));
    match store.adopt(&offer.old, &offer.current) {
        Ok(_) => {
            app.agent.history_offer = None;
        }
        Err(error) => {
            app.agent.status = trf("Couldn't continue the conversation: {error}.", &[("error", &error)]);
        }
    }
}

/// Start fresh: no adoption, and the same path and fingerprint are not offered again.
fn dismiss_history_offer(app: &mut FigApp) {
    if let Some(offer) = app.agent.history_offer.take() {
        app.agent.history_dismissed = Some((offer.current, offer.fingerprint));
    }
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
    if prompt.is_empty() && app.agent.attachments.is_empty() {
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
    if app.agent.attachments.has_images() && !profile.supports_vision {
        app.agent.attachment_message =
            tr("The model does not accept images. Turn off image attachments or turn on \"Model accepts images\" in Provider settings.").to_string();
        app.agent.attachment_is_error = true;
        return;
    }
    let attachment_prompt = app.agent.attachments.prompt_text();
    let mut user_text = prompt.clone();
    if !attachment_prompt.text.is_empty() {
        if !user_text.is_empty() {
            user_text.push_str("\n\n");
        }
        user_text.push_str(&attachment_prompt.text);
    }
    let images = app.agent.attachments.images();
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
    let worker_user_text = user_text;
    let worker_images = images;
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
        agent.transcript_mut().push(Message::user_with_images(worker_user_text, worker_images));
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
    let shown_prompt = if prompt.is_empty() { tr("Attachments").to_string() } else { prompt.clone() };
    rt.lines.push(Line { role: "user".into(), text: shown_prompt });
    rt.last_prompt = prompt;
    rt.attachment_message.clear();
    rt.attachment_is_error = false;
    rt.tool_rx = Some(tool_rx);
    rt.event_rx = Some(event_rx);
    rt.stop = Some(stop);
    rt.approval_tx = Some(approval_tx);
    rt.awaiting_cost = None;
    rt.state = state;
}
