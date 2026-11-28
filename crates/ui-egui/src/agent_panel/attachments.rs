//! Attachment helpers for the agent panel: reading a picked file, the clipboard, and the
//! message the panel shows about either.

use std::path::PathBuf;

use figcraft_agent::attachments::{Attachment, AttachmentError, AttachmentKind, kind_for_path};
use figcraft_agent::provider::Profile;
use figcraft_agent::settings::AgentSettings;

use crate::FigApp;
use crate::i18n::{tr, trf};

pub(super) use figcraft_agent::attachments::format_bytes;

pub(super) const ATTACH_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "pdf", "docx"];

/// The active profile, loaded when a file is attached or a turn starts.
fn active_profile(app: &FigApp) -> Option<Profile> {
    AgentSettings::load_active(&app.services.config_dir()?)
}

/// The panel's name for an attachment's type (the agent keeps the English label for the prompt).
pub(super) fn attachment_type_label(kind: AttachmentKind) -> &'static str {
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
pub(super) fn apply_attachment_path(app: &mut FigApp, path: PathBuf) {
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
pub(super) fn attach_clipboard(app: &mut FigApp) {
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
