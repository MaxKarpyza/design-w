//! The desktop app's `--join` entry point, kept so its command line still compiles. Collaboration
//! sessions are no longer part of this UI: an invite link is refused rather than silently ignored.

use crate::FigApp;

/// Refuse an invite link passed on the command line.
pub fn open_invite(app: &mut FigApp, _link: &str) {
    app.show_error(crate::i18n::tr("Invite links are not supported in this build").to_string());
}
