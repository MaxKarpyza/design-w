//! New project: a folder with a design and a `DESIGN-S.md` (R28.1).

use egui::{Context, RichText};
use figcraft_agent::project;

#[derive(Clone)]
struct State {
    open: bool,
    name: String,
    base: String,
    status: String,
}

fn state_id() -> egui::Id {
    egui::Id::unique("design_s_new_project")
}

fn default_base() -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    home.join("Documents/DESIGN-S").to_string_lossy().into_owned()
}

pub fn open(ctx: &Context) {
    ctx.data_mut(|data| {
        let state = State { open: true, name: String::new(), base: default_base(), status: String::new() };
        data.insert_temp(state_id(), state);
    });
}

pub fn show(app: &mut crate::FigApp, ctx: &Context) {
    let mut state = ctx.data_mut(|data| data.get_temp::<State>(state_id())).unwrap_or(State {
        open: false,
        name: String::new(),
        base: default_base(),
        status: String::new(),
    });
    if !state.open {
        return;
    }
    let mut open_window = true;
    super::window("New project", ctx).open(&mut open_window).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut state.name).desired_width(300.0));
        });
        ui.horizontal(|ui| {
            ui.label("Create in");
            ui.add(egui::TextEdit::singleline(&mut state.base).desired_width(300.0));
        });
        ui.label(RichText::new("The folder gets <name>.figcraft and DESIGN-S.md; images stay inside the file.").small().weak());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Create").clicked() {
                create(app, &mut state);
            }
            if ui.button("Cancel").clicked() {
                state.open = false;
            }
        });
        if !state.status.is_empty() {
            ui.label(&state.status);
        }
    });
    if !open_window {
        state.open = false;
    }
    ctx.data_mut(|data| data.insert_temp(state_id(), state));
}

fn create(app: &mut crate::FigApp, state: &mut State) {
    let name = state.name.trim();
    if name.is_empty() {
        state.status = "Give the project a name".into();
        return;
    }
    let base = std::path::PathBuf::from(state.base.trim());
    if base.as_os_str().is_empty() {
        state.status = "Choose a folder".into();
        return;
    }
    let folder = base.join(name);
    match project::create(&folder, name) {
        Ok(paths) => {
            let file = paths.design.to_string_lossy().to_string();
            if app.run_user("file.open", serde_json::json!(file)).is_some() {
                app.ui.home = false;
                state.open = false;
            } else {
                state.status = "The project was created but the file did not open".into();
            }
        }
        Err(error) => state.status = error.to_string(),
    }
}
