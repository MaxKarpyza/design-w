//! The in-app agent test surface: a provider profile and one turn (R13, R22 stage).
//!
//! The desktop app does not have the full agent panel yet. This window is the first usable
//! surface: it saves an OpenAI-compatible profile to `agent.json` and runs one turn on the open
//! document through the same tool host the CLI uses. A turn blocks the window while it runs and
//! has no Stop yet; that is the next step, not a hidden limitation.

use egui::{Context, RichText};
use figcraft_agent::context::Budget;
use figcraft_agent::provider::{Message, OpenAiProvider, Profile, Profiles, Secret};
use figcraft_agent::run::{AgentLoop, RunConfig, system_with_skills};
use figcraft_agent::settings::AgentSettings;
use figcraft_agent::tools::{SessionHost, default_registry};

use crate::{FigApp, Session};

#[derive(Clone)]
struct State {
    open: bool,
    loaded: bool,
    base_url: String,
    model: String,
    key: String,
    window: u64,
    prompt: String,
    status: String,
    transcript: Vec<(String, String)>,
    models: Vec<(String, Option<u64>)>,
    context_note: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            loaded: false,
            base_url: String::new(),
            model: String::new(),
            key: String::new(),
            window: 200_000,
            prompt: String::new(),
            status: String::new(),
            transcript: Vec::new(),
            models: Vec::new(),
            context_note: String::new(),
        }
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("design_s_agent_dialog")
}

/// Open the window from Preferences.
pub fn open(ctx: &Context) {
    ctx.data_mut(|data| {
        let mut state = data.get_temp::<State>(state_id()).unwrap_or_default();
        state.open = true;
        data.insert_temp(state_id(), state);
    });
}

pub fn show(app: &mut FigApp, ctx: &Context) {
    let mut state = ctx.data_mut(|data| data.get_temp::<State>(state_id()).unwrap_or_default());
    if !state.open {
        return;
    }
    if !state.loaded {
        if let Some(dir) = app.services.config_dir()
            && let Ok(profile) = AgentSettings::load_from(&AgentSettings::path_in(&dir)).active_profile().cloned()
        {
            state.base_url = profile.base_url.clone();
            state.model = profile.default_model.clone();
            state.key = profile.api_key.expose().to_string();
            state.window = profile.window();
            state.context_note = format!("Saved context window: {}", state.window);
        }
        state.loaded = true;
    }
    let mut open = true;
    super::window("Agent (test)", ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.label(RichText::new("Provider (OpenAI-compatible)").strong());
        ui.horizontal(|ui| {
            ui.label("Base URL");
            ui.add(egui::TextEdit::singleline(&mut state.base_url).desired_width(330.0).hint_text("https://api.openai.com/v1"));
        });
        ui.horizontal(|ui| {
            ui.label("Model");
            ui.add(egui::TextEdit::singleline(&mut state.model).desired_width(250.0).hint_text("gpt-4.1"));
            if ui.button("Refresh models").clicked() {
                refresh_models(&mut state);
            }
        });
        if !state.models.is_empty() {
            let selected = state.model.clone();
            let mut chosen = None;
            egui::ComboBox::from_id_salt("agent_model_list")
                .selected_text(if selected.is_empty() { "Choose a model" } else { selected.as_str() })
                .show_ui(ui, |ui| {
                    for (id, window) in &state.models {
                        if ui.selectable_label(selected == *id, id).clicked() {
                            chosen = Some((id.clone(), *window));
                        }
                    }
                });
            if let Some((id, window)) = chosen {
                state.model = id;
                apply_context(&mut state, window);
            }
        }
        if !state.context_note.is_empty() {
            ui.label(RichText::new(&state.context_note).small().weak());
        }
        ui.label(RichText::new("Compaction starts at 80% of the context left after the answer reserve.").small().weak());
        ui.horizontal(|ui| {
            ui.label("API key");
            ui.add(egui::TextEdit::singleline(&mut state.key).password(true).desired_width(330.0));
        });
        ui.horizontal(|ui| {
            ui.label("Context window");
            ui.add(egui::DragValue::new(&mut state.window).range(1_000..=2_000_000));
        });
        if ui.button("Save provider").clicked() {
            save(app, &mut state);
        }
        ui.separator();
        ui.label(RichText::new("One turn").strong());
        ui.add(egui::TextEdit::multiline(&mut state.prompt).desired_rows(3).desired_width(f32::INFINITY).hint_text("What should the agent do?"));
        if ui.button("Run").clicked() {
            run(app, &mut state);
        }
        if ui.button("Clear transcript").clicked() {
            state.transcript.clear();
        }
        ui.label(RichText::new("A turn blocks the window and has no Stop yet; edits are one history step per command.").small().weak());
        if !state.status.is_empty() {
            ui.label(&state.status);
        }
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (role, text) in &state.transcript {
                let shown: String = text.chars().take(2_000).collect();
                ui.label(RichText::new(format!("{role}: {shown}")).monospace().small());
            }
        });
    });
    if !open {
        state.open = false;
    }
    ctx.data_mut(|data| data.insert_temp(state_id(), state));
}

fn refresh_models(state: &mut State) {
    if state.base_url.trim().is_empty() {
        state.status = "Enter the base URL first".into();
        return;
    }
    match figcraft_agent::provider::list_models(state.base_url.trim(), &Secret::new(state.key.trim())) {
        Ok(models) => {
            let count = models.len();
            state.models = models.into_iter().map(|m| (m.id, m.context_window)).collect();
            state.status = if count == 0 { "The endpoint listed no models".into() } else { format!("{count} models") };
        }
        Err(error) => state.status = format!("Could not list models: {error}"),
    }
}

fn apply_context(state: &mut State, window: Option<u64>) {
    match window.filter(|w| *w > 0) {
        Some(window) => {
            state.window = window;
            state.context_note = format!("Context window from the provider: {window}");
        }
        None => {
            state.window = figcraft_agent::provider::profiles::DEFAULT_CONTEXT_WINDOW;
            state.context_note = format!("Could not determine the model's context window; using {}.", state.window);
        }
    }
}

fn save(app: &mut FigApp, state: &mut State) {
    let Some(dir) = app.services.config_dir() else {
        state.status = "No settings folder is available".into();
        return;
    };
    let mut profile = Profile::new("Default", state.base_url.trim(), state.model.trim());
    profile.api_key = Secret::new(state.key.trim());
    if state.window > 0 {
        profile.context_window = state.window;
    }
    if let Err(error) = profile.validate() {
        state.status = error.to_string();
        return;
    }
    let mut profiles = Profiles::new();
    if let Err(error) = profiles.add(profile) {
        state.status = error.to_string();
        return;
    }
    let mut settings = AgentSettings::new();
    settings.profiles = profiles;
    state.status = match settings.save_to(&AgentSettings::path_in(&dir)) {
        Ok(()) => "Provider saved".into(),
        Err(error) => format!("Could not save the provider: {error}"),
    };
}

fn run(app: &mut FigApp, state: &mut State) {
    let Some(dir) = app.services.config_dir() else {
        state.status = "No settings folder is available".into();
        return;
    };
    let settings = AgentSettings::load_from(&AgentSettings::path_in(&dir));
    let Ok(profile) = settings.active_profile().cloned() else {
        state.status = "Save a provider first (base URL, model, API key)".into();
        return;
    };
    if state.prompt.trim().is_empty() {
        state.status = "Write what the agent should do".into();
        return;
    }
    state.status = "Working…".into();
    let session = std::mem::replace(&mut app.session, Session::empty());
    let path = session.ds().ok().and_then(|ds| ds.path.clone());
    let mut host = SessionHost::new(session);
    if let Some(path) = &path
        && let Some(folder) = std::path::Path::new(path).parent()
    {
        host.file_tools().roots.add_document_folder(folder);
    }
    let mut system = system_with_skills(host.skills(), &state.prompt);
    if let Some(path) = &path
        && let Some(file) = figcraft_agent::project::ProjectContext::discover(std::path::Path::new(path))
        && let Ok(context) = figcraft_agent::project::ProjectContext::from_file(&file)
    {
        system.push_str("\n\nPROJECT CONTEXT (DESIGN-S.md; keep it a summary)\n");
        system.push_str(&context.inject());
    }
    let provider = OpenAiProvider::new(profile.base_url.clone(), profile.api_key.clone());
    let config = RunConfig {
        model: profile.default_model.clone(),
        temperature: profile.temperature,
        max_steps: 30,
        // The test surface has no approval dialog yet; the turn runs to its own fuses.
        cost_warning_usd: 1_000.0,
        ..RunConfig::default()
    };
    let budget = Budget::for_window(profile.window());
    let mut agent = AgentLoop::new(&provider, &mut host, default_registry(), system, budget, config);
    agent.transcript_mut().push(Message::user(state.prompt.trim()));
    let outcome = agent.run();
    let messages = agent.transcript().messages();
    drop(agent);
    app.session = host.into_session();
    state.transcript = messages.iter().map(|m| (m.role.as_str().to_string(), m.text.clone())).collect();
    state.status = format!("{outcome:?}");
}
