//! Desktop services: native file dialogs, clipboard, URLs, persisted preferences.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use figcraft_engine::{Prefs, Session};
use figcraft_ui_egui::{DialogFuture, FigApp, Services};
use serde_json::{Value, json};

pub struct Desktop {
    clipboard: Option<arboard::Clipboard>,
    egui_ctx: Option<egui::Context>,
    /// Where the preferences live ([`config_dir`]).
    dir: Option<PathBuf>,
    pub prefs: Option<Prefs>,
    /// The system's reduce-motion setting (read in the background at startup).
    reduce_motion: Arc<AtomicBool>,
    /// The system's colour scheme ([`watch_system_dark`]): 0 unknown, 1 dark, 2 light.
    dark: Arc<AtomicU8>,
    /// The system's interface language (read at startup).
    language: Option<String>,
    /// Recovery copies of unsaved files (written at once after a panic).
    recovery: crate::recovery::Shared,
    /// The folder of the last file or folder a dialog picked, where the next one starts.
    last_folder: Arc<Mutex<Option<PathBuf>>>,
}

/// The settings folder's name in the platform folder (R30: `Application Support/DESIGN-S`), and
/// craft-settings' app id: `DESIGN_S_CONFIG_DIR` names another folder.
const APP_ID: &str = "DESIGN-S";

/// Where the preferences and recovery copies live ([`settings_dir`]), or the Nightly's private
/// profile.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_for(crate::launch_profile::current(), &craft_settings::Probe { platform_config_dir: platform_dir(), ..Default::default() })
}

/// The data root this launch uses: every piece of user state (the preferences and recent files,
/// the recovery copies) hangs off it, so a Nightly build keeps all of it in the profile the
/// Launcher handed it and the stable app's folder is never read or written.
/// Stable resolves the folder exactly as it always did.
pub(crate) fn config_dir_for(profile: &crate::launch_profile::Profile, probe: &craft_settings::Probe) -> Option<PathBuf> {
    profile.root().map(Path::to_path_buf).or_else(|| settings_dir(probe))
}

/// The platform's config folder, read from the environment as before: `%APPDATA%` on Windows,
/// so a test's own `APPDATA` keeps the app away from the user's settings.
fn platform_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

/// The settings folder by the suite's rules (craft-settings), from what `probe` sees:
/// `DESIGN_S_CONFIG_DIR` (set but empty: none, nothing read or written); a `portable` file next
/// to the executable, which puts them in `config/` beside it; else
/// `DESIGN-S` in the platform folder. A portable folder without
/// preferences yet starts with a copy of the platform folder's, so an existing copy that becomes
/// portable keeps its settings; the original stays for an installed app. No platform folder: none.
pub(crate) fn settings_dir(probe: &craft_settings::Probe) -> Option<PathBuf> {
    use craft_settings::{Location, Portable, Rule};
    let resolved = craft_settings::paths::resolve(APP_ID, &Portable::DEFAULT, &Location::Auto, probe);
    match (&resolved.rule, &resolved.dir, &probe.platform_config_dir) {
        (Rule::Portable, Some(dir), Some(platform)) => seed(dir, &platform.join(APP_ID)),
        // The current directory instead: settings would follow wherever the app was started.
        (Rule::Fallback, ..) => return None,
        _ => {}
    }
    resolved.dir
}

/// Copy `from`'s preferences into the folder `to` when it has none (owner-only, as written).
fn seed(to: &Path, from: &Path) {
    let (target, source) = (to.join(STATE), from.join(STATE));
    if target.exists() || !source.is_file() {
        return;
    }
    let copied = std::fs::read(&source).and_then(|bytes| std::fs::create_dir_all(to).and_then(|()| write_private(&target, &bytes)));
    match copied {
        Ok(()) => log::info!("preferences: copied {} into the portable folder {}", source.display(), to.display()),
        Err(e) => log::warn!("preferences: couldn't copy them into the portable folder {}: {e}", to.display()),
    }
}

impl Desktop {
    pub fn load(recovery: crate::recovery::Shared) -> Self {
        Self::load_from(config_dir(), recovery)
    }

    /// With the preferences kept in `dir`.
    pub fn load_from(dir: Option<PathBuf>, recovery: crate::recovery::Shared) -> Self {
        let state: Value =
            dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(STATE)).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
        let prefs = state.get("prefs").and_then(|p| serde_json::from_value::<Prefs>(p.clone()).ok()).map(|mut p| {
            // Recent files lived next to the preferences before they moved into them.
            if p.recent_files.is_empty()
                && let Some(old) = state.get("recents").and_then(Value::as_array)
            {
                p.recent_files = old.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
            }
            p.recent_files.truncate(figcraft_engine::cmd::file::MAX_RECENT);
            p
        });
        let reduce_motion = Arc::new(AtomicBool::new(false));
        let flag = reduce_motion.clone();
        std::thread::spawn(move || flag.store(system_reduce_motion(), Ordering::Relaxed));
        let dark = Arc::new(AtomicU8::new(DARK_UNKNOWN));
        Self {
            clipboard: arboard::Clipboard::new().ok(),
            egui_ctx: None,
            dir,
            prefs,
            reduce_motion,
            dark,
            language: system_language(),
            recovery,
            last_folder: Arc::default(),
        }
    }

    /// Windows reads the colour scheme itself; this does nothing here and keeps the trait's
    /// signature.
    pub fn follow_system_dark(&self, wake: impl Fn() + Send + 'static) {
        let _ = wake;
    }
}

/// The system's preferred interface languages, most preferred first, comma-separated
/// ("nl-NL,de-DE,en-US"): Windows' language list. The UI shows the first language in the list
/// that has a catalog. Windows keeps only its first preferred language (and English when it has
/// no catalog): that
/// list is also the input-language list, so a language added for a keyboard (Deutsch on a Polish
/// system) must not decide the interface language.
fn system_language() -> Option<String> {
    windows::System::UserProfile::GlobalizationPreferences::Languages()
        .and_then(|l| l.GetAt(0))
        .map(|s| s.to_string())
        .inspect_err(|e| log::info!("language: can't read the system languages: {e}"))
        .ok()
}

/// Whether the system's accessibility settings ask for reduced motion: Windows' animation
/// effects (`UISettings.AnimationsEnabled`), macOS's Reduce motion, GNOME's animations.
fn system_reduce_motion() -> bool {
    match windows::UI::ViewManagement::UISettings::new().and_then(|s| s.AnimationsEnabled()) {
        Ok(on) => !on,
        Err(e) => {
            log::info!("reduce motion: can't read the animation setting: {e}");
            false
        }
    }
}

/// [`Desktop::dark`]: the colour scheme is unknown, dark, or light.
const DARK_UNKNOWN: u8 = 0;
const DARK_DARK: u8 = 1;
const DARK_LIGHT: u8 = 2;

/// Show `path` in the file manager, off this thread: the desktop may be slow to answer and the
/// file manager keeps running.
fn reveal(path: &Path) -> std::io::Result<()> {
    let path = path.to_path_buf();
    let show = move || {
        if let Err(e) = show_in_file_manager(&path) {
            log::warn!("show in folder: {}: {e}", path.display());
        }
    };
    std::thread::Builder::new().name("figcraft-reveal".into()).spawn(show).map(|_| ())
}

/// `path` selected in Explorer.
fn show_in_file_manager(path: &Path) -> std::io::Result<()> {
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(path);
    let mut command = {
        let mut c = std::process::Command::new("explorer");
        c.arg(arg);
        c
    };
    // Waited for so it leaves no zombie.
    command.spawn()?.wait().map(|_| ())
}

/// The preferences' file in the config folder.
const STATE: &str = "state.json";

/// Everything quitting keeps, all done when it returns (macOS then ends the process): the
/// preferences in `dir` with the files open now, which the next start reopens, and where each was
/// left, and this run's recovery copies ([`Recovery::quit`](crate::recovery::Recovery::quit)).
pub fn shutdown(app: &mut FigApp, dir: Option<&Path>, recovery: Option<crate::recovery::Recovery>) {
    app.session.remember_open_files();
    app.session.remember_views();
    if let Some(dir) = dir {
        write_prefs(dir, &app.session.prefs);
    }
    if let Some(r) = recovery {
        r.quit(&app.session, app.ui.quit);
    }
}

/// Write `prefs` to `dir` atomically (a temporary file renamed over the old one: a crash leaves
/// either version whole). They hold online owner tokens, so on Unix only the owner can read them.
pub(crate) fn write_prefs(dir: &Path, prefs: &Prefs) {
    let tmp = dir.join("state.json.tmp");
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| write_private(&tmp, json!({"prefs": prefs}).to_string().as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, dir.join(STATE)));
    if let Err(e) = written {
        log::warn!("preferences: couldn't save them in {}: {e}", dir.display());
    }
}

/// Write `bytes` to `path`.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    let mut f = o.open(path)?;
    f.write_all(bytes)
}

thread_local! {
    /// While the main window draws: a dialog parented to it, so a dialog opened from it stays in
    /// front of it (a sheet on macOS). eframe gives other windows no handle: theirs have no parent.
    static PARENT: RefCell<Option<rfd::AsyncFileDialog>> = const { RefCell::new(None) };
}

/// Run the main window's frame `f` with the dialogs it opens parented to `frame`'s window.
pub fn parented<R>(frame: &eframe::Frame, f: impl FnOnce() -> R) -> R {
    PARENT.with(|p| p.replace(Some(rfd::AsyncFileDialog::new().set_parent(frame))));
    let r = f();
    PARENT.with(|p| p.replace(None));
    r
}

/// A dialog with `title`, parented to the main window while it draws.
fn dialog(title: &str) -> rfd::AsyncFileDialog {
    PARENT.with(|p| p.borrow().clone()).unwrap_or_default().set_title(title)
}

/// The dialog opens now; its future gives the path picked.
fn picked(pick: impl Future<Output = Option<rfd::FileHandle>> + 'static) -> DialogFuture {
    Box::pin(async move { pick.await.map(|f| f.path().to_path_buf()) })
}

/// Read the clipboard (the system's own reads don't wait on the app that copied).
fn read_clipboard<T>(c: &mut arboard::Clipboard, read: fn(&mut arboard::Clipboard) -> Option<T>) -> Option<T> {
    read(c)
}

/// Native Save as filters; other callers keep their existing combined filter.
fn save_filters<'a>(exts: &'a [&'a str]) -> Vec<(&'static str, &'a [&'a str])> {
    if exts == ["figcraft", "fig"] {
        vec![("DESIGN-S (.figcraft)", &exts[..1]), (figcraft_ui_egui::i18n::tr(".fig (experimental)"), &exts[1..])]
    } else {
        vec![("File", exts)]
    }
}

/// The folder to start the next dialog in once `path` was picked: the file's folder, or the folder
/// picked itself.
pub(crate) fn folder_to_remember(path: &Path, is_folder: bool) -> Option<PathBuf> {
    let folder = if is_folder { Some(path) } else { path.parent() };
    folder.filter(|f| !f.as_os_str().is_empty()).map(Path::to_path_buf)
}

/// The remembered folder, unless it is gone since: then the system's own choice.
pub(crate) fn start_folder(last: Option<PathBuf>) -> Option<PathBuf> {
    last.filter(|f| f.is_dir())
}

impl Desktop {
    /// A dialog that starts in the last folder used. The Linux portal does not remember it between
    /// dialogs as macOS and Windows do.
    fn dialog_in_last_folder(&self, title: &str) -> rfd::AsyncFileDialog {
        let dialog = dialog(title);
        match start_folder(self.last_folder.lock().ok().and_then(|l| l.clone())) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }
}

/// `pick`, with the folder of what it picks kept in `last` for the next dialog.
pub(crate) fn remembering(last: Arc<Mutex<Option<PathBuf>>>, pick: DialogFuture, is_folder: bool) -> DialogFuture {
    Box::pin(async move {
        let path = pick.await?;
        if let (Some(folder), Ok(mut last)) = (folder_to_remember(&path, is_folder), last.lock()) {
            *last = Some(folder);
        }
        Some(path)
    })
}

impl Services for Desktop {
    fn config_dir(&self) -> Option<PathBuf> {
        crate::services::config_dir()
    }

    fn pick_open(&mut self, title: &str, exts: &[&str]) -> DialogFuture {
        let pick = picked(self.dialog_in_last_folder(title).add_filter("Supported files", exts).pick_file());
        remembering(self.last_folder.clone(), pick, false)
    }
    fn pick_save(&mut self, title: &str, name: &str, exts: &[&str]) -> DialogFuture {
        let mut dialog = self.dialog_in_last_folder(title).set_file_name(name);
        for (label, extensions) in save_filters(exts) {
            dialog = dialog.add_filter(label, extensions);
        }
        let pick = picked(dialog.save_file());
        remembering(self.last_folder.clone(), pick, false)
    }
    fn pick_folder(&mut self, title: &str) -> DialogFuture {
        let pick = picked(self.dialog_in_last_folder(title).pick_folder());
        remembering(self.last_folder.clone(), pick, true)
    }
    fn clipboard_set_text(&mut self, s: &str) {
        if let Some(ctx) = &self.egui_ctx {
            ctx.copy_text(s.to_string());
        }
    }
    fn set_egui_context(&mut self, ctx: &egui::Context) {
        self.egui_ctx = Some(ctx.clone());
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        read_clipboard(self.clipboard.as_mut()?, |c| c.get_text().ok())
    }
    fn clipboard_get_html(&mut self) -> Option<String> {
        read_clipboard(self.clipboard.as_mut()?, |c| c.get().html().ok())
    }
    fn clipboard_set_png(&mut self, w: u32, h: u32, rgba: &[u8]) {
        if let Some(c) = self.clipboard.as_mut() {
            let _ = c.set_image(arboard::ImageData { width: w as usize, height: h as usize, bytes: std::borrow::Cow::Borrowed(rgba) });
        }
    }
    fn clipboard_get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let img = read_clipboard(self.clipboard.as_mut()?, |c| c.get_image().ok())?;
        let (w, h) = (u32::try_from(img.width).ok()?, u32::try_from(img.height).ok()?);
        // Refuse absurd sizes (and mismatched buffers) rather than allocate.
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 || img.bytes.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some((w, h, img.bytes.into_owned()))
    }
    fn open_url(&mut self, url: &str) {
        let _ = webbrowser::open(url);
    }
    fn reveal_path(&mut self, path: &Path) {
        if let Err(e) = reveal(path) {
            log::warn!("show in folder: {}: {e}", path.display());
        }
    }
    fn save_prefs(&mut self, prefs: &Prefs) {
        if let Some(dir) = &self.dir {
            write_prefs(dir, prefs);
        }
    }
    fn emergency_save(&mut self, session: &Session) {
        if let Some(r) = crate::recovery::lock(&self.recovery).as_mut() {
            r.write(session, true);
            // Earlier runs' copies now covered go, so the next start doesn't open them twice.
            r.settle(session);
        }
    }
    fn reduce_motion(&self) -> bool {
        self.reduce_motion.load(Ordering::Relaxed)
    }
    fn system_dark(&self) -> Option<bool> {
        match self.dark.load(Ordering::Relaxed) {
            DARK_DARK => Some(true),
            DARK_LIGHT => Some(false),
            _ => None,
        }
    }
    fn gamepad_held(&mut self) -> u32 {
        crate::gamepad::held()
    }
    fn system_language(&self) -> Option<String> {
        self.language.clone()
    }
}

/// The window icon from the bundled app icon (if present).
pub fn window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/app-icon/design-s-256.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width: w, height: h })
}

#[cfg(test)]
mod save_filter_tests {
    use super::save_filters;

    #[test]
    fn native_and_fig_save_filters_are_separate_with_native_first() {
        let extensions = ["figcraft", "fig"];
        assert_eq!(
            save_filters(&extensions),
            vec![("DESIGN-S (.figcraft)", &extensions[..1]), (figcraft_ui_egui::i18n::tr(".fig (experimental)"), &extensions[1..])]
        );
    }

    #[test]
    fn other_save_filters_keep_one_combined_group() {
        for extensions in [&["figcraft"][..], &["fig"][..], &["png"][..], &["png", "jpg", "webp"][..], &[][..]] {
            assert_eq!(save_filters(extensions), vec![("File", extensions)]);
        }
    }
}
