//! When the window can't open.
//!
//! Release builds on Windows have no console, so an error from `eframe::run_native` (no usable
//! graphics adapter, a surface or device the driver refuses) went to a standard error nobody sees
//! and the app quit without a word (#261). Now it is logged and shown in a message box.

/// Log the failure and, unless `quiet` (tests: a message box would block the run), show it in a
/// message box. `tried`: the graphics APIs the app started again with before this failure
/// ([`crate::graphics::Plan::finish`]).
pub fn failed(error: &eframe::Error, quiet: bool, tried: Option<&str>) {
    if quiet {
        return;
    }
    // In the interface language: the text and its catalog entries are the UI crate's.
    let text = design_w_ui_egui::dialogs::window_failed(&error.to_string(), std::env::var_os("WGPU_BACKEND").is_some(), tried);
    // Standard error even when RUST_LOG turned errors off.
    if log::log_enabled!(log::Level::Error) {
        log::error!("{text}");
    } else {
        eprintln!("design-w: {text}");
    }
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("DESIGN-W")
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}
