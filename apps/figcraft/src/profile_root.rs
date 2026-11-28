//! App-owned nightly profile fences; no stable fallback, migration or process environment changes.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// The portable marker and folder FigCraft already uses (`craft_settings::Portable::DEFAULT`): a
/// `portable` file beside the executable keeps the settings in `config/` beside it.
const PORTABLE_MARKER: &str = "portable";
/// What a portable copy holds beside its marker.
const PORTABLE_EXES: [&str; 1] = ["figcraft.exe"];

fn absolute(path: PathBuf, label: &str) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("{label} must be absolute and contain no parent traversal"));
    }
    Ok(path)
}

fn required_base(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Result<PathBuf, String> {
    let value = env(key).filter(|v| !v.is_empty()).ok_or_else(|| format!("cannot establish the stable {key} boundary"))?;
    absolute(PathBuf::from(value), key)
}

/// Resolve existing ancestors before creating anything. A dangling link or inaccessible ancestor
/// is not a missing directory that may be replaced or followed later.
fn canonical_future(path: &Path) -> Result<PathBuf, String> {
    let mut parent = path;
    let mut missing = Vec::new();
    loop {
        match std::fs::symlink_metadata(parent) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(parent.file_name().ok_or("the profile root has no existing ancestor")?.to_os_string());
                parent = parent.parent().ok_or("the profile root has no existing ancestor")?;
            }
            Err(error) => return Err(format!("cannot inspect the profile boundary: {error}")),
        }
    }
    let mut resolved = std::fs::canonicalize(parent).map_err(|e| format!("cannot resolve the profile boundary: {e}"))?;
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

/// Windows paths compare case-insensitively.
fn overlaps(a: &Path, b: &Path) -> bool {
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned().to_lowercase()).collect::<Vec<_>>();
    let (a, b) = (parts(a), parts(b));
    a.starts_with(&b) || b.starts_with(&a)
}

fn installation_boundary(exe: &Path) -> Result<PathBuf, String> {
    exe.parent().map(Path::to_path_buf).ok_or_else(|| "cannot establish the installation boundary".into())
}

/// Every stable data root of this app (the settings folder `services::config_dir` uses, the
/// installer's folders), so a nightly profile can never read or sweep stable user state.
fn forbidden_roots(env: &impl Fn(&str) -> Option<OsString>, exe: &Path) -> Result<Vec<PathBuf>, String> {
    let mut roots =
        ["APPDATA", "LOCALAPPDATA"].into_iter().map(|key| required_base(env, key).map(|p| p.join("DESIGN-S"))).collect::<Result<Vec<_>, _>>()?;
    // The MSI's per-user folder (figcraft.wxs installs under ArtCraft). A custom install
    // folder is not known here; the executable's own folder is fenced below.
    roots.push(required_base(env, "LOCALAPPDATA")?.join("Programs").join("ArtCraft").join("DESIGN-S"));
    for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = env(key).filter(|v| !v.is_empty()) {
            roots.push(absolute(PathBuf::from(base), key)?.join("ArtCraft").join("DESIGN-S"));
        }
    }
    roots.push(installation_boundary(exe)?);
    roots.into_iter().map(|p| canonical_future(&p)).collect()
}

fn private_subdirectory(root: &Path, name: impl AsRef<Path>, label: &str) -> Result<PathBuf, String> {
    let chosen = canonical_future(&absolute(root.to_path_buf(), "the nightly profile root")?)?;
    let child = canonical_future(&chosen.join(name))?;
    if child == chosen || !child.starts_with(&chosen) {
        return Err(format!("the nightly {label} must stay inside its selected profile"));
    }
    Ok(child)
}

/// Every existing entry directly in the profile (logs, settings and so on) must resolve
/// inside it, so a link there cannot point Nightly's writes at another app's data.
fn entries_stay_inside(root: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("cannot inspect the nightly profile: {error}")),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot inspect the nightly profile: {e}"))?;
        private_subdirectory(root, entry.file_name(), "profile entry")?;
    }
    Ok(())
}

/// A portable FigCraft copy: the marker file beside the executable.
fn portable_copy(dir: &Path) -> bool {
    dir.join(PORTABLE_MARKER).is_file() && PORTABLE_EXES.iter().any(|exe| dir.join(exe).exists())
}

/// The portable layout in both the supplied and resolved path: the chosen folder itself or any
/// ancestor is a portable copy. A marker only counts beside a FigCraft executable, so an unrelated
/// `portable` file higher up (in a user folder or at a drive root) does not refuse the profile, and
/// a folder merely named `config` is not a portable settings folder.
fn is_portable_layout(path: &Path) -> bool {
    path.ancestors().any(portable_copy)
}

/// The app's exclusive write probe: the nightly profile must be writable without touching any
/// stable folder, and a failed probe never falls back to the stable settings folder. Each attempt
/// uses a fresh name, so a probe left by a killed run (or a concurrent one) never blocks a writable
/// profile, and only the entry this attempt created is removed.
pub fn ensure_writable(dir: &Path) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    for _ in 0..16 {
        let probe = dir.join(format!("nightly-write-probe-{}-{nanos}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(file) => {
                drop(file);
                return std::fs::remove_file(probe);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no fresh name for the nightly write probe"))
}

/// The writable hook is injected so filesystem boundary tests exercise the real policy without
/// starting the app or changing global state.
pub fn validate(
    root: &Path,
    env: impl Fn(&str) -> Option<OsString>,
    exe: Option<&Path>,
    writable: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    absolute(root.to_path_buf(), "the nightly profile root")?;
    if env("DESIGN_S_CONFIG_DIR").is_some_and(|v| !v.is_empty()) {
        return Err("nightly-v1 cannot be combined with DESIGN_S_CONFIG_DIR".into());
    }
    let chosen = canonical_future(root)?;
    if is_portable_layout(root) || is_portable_layout(&chosen) {
        return Err("the nightly root must not use a portable DESIGN-S installation or its config folder".into());
    }
    let exe = absolute(exe.ok_or("cannot establish the installation boundary")?.to_path_buf(), "the executable")?;
    let forbidden = forbidden_roots(&env, &exe)?;
    if forbidden.iter().any(|stable| overlaps(&chosen, stable)) {
        return Err("the nightly root must not overlap stable data or an installation".into());
    }
    entries_stay_inside(&chosen)?;
    // Recovery can read, adopt, overwrite and sweep entries. Never let its alias leave this
    // private profile, including toward a stable portable folder not in our known roots.
    private_subdirectory(&chosen, "Recovery", "recovery folder")?;
    let mut create = std::fs::DirBuilder::new();
    create.recursive(true);
    create.create(&chosen).map_err(|e| format!("cannot create the nightly profile: {e}"))?;
    let confirmed = std::fs::canonicalize(&chosen).map_err(|e| format!("cannot resolve the created nightly profile: {e}"))?;
    if confirmed != chosen || forbidden.iter().any(|stable| overlaps(&confirmed, stable)) {
        return Err("the nightly profile changed while it was being validated".into());
    }
    private_subdirectory(&confirmed, "Recovery", "recovery folder")?;
    entries_stay_inside(&confirmed)?;
    writable(&confirmed).map_err(|e| format!("the nightly profile is not writable: {e}"))?;
    Ok(confirmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// The portable settings folder beside a portable copy's executable.
    const PORTABLE_DIR: &str = "config";

    struct Fixture {
        root: PathBuf,
        env: BTreeMap<String, OsString>,
        exe: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = loop {
                let candidate =
                    std::env::temp_dir().join(format!("figcraft-profile-policy-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
                match std::fs::create_dir(&candidate) {
                    Ok(()) => break std::fs::canonicalize(candidate).unwrap(),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create owned fixture: {error}"),
                }
            };
            let home = root.join("home");
            let exe = root.join("install/figcraft.exe");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, b"fixture executable, never run").unwrap();
            let env = [("HOME", home), ("APPDATA", root.join("roaming")), ("LOCALAPPDATA", root.join("local"))]
                .into_iter()
                .map(|(key, value)| (key.into(), value.into_os_string()))
                .collect();
            Self { root, env, exe }
        }

        fn get(&self, key: &str) -> Option<OsString> {
            self.env.get(key).cloned()
        }

        fn check(&self, root: &Path) -> Result<PathBuf, String> {
            validate(
                root,
                |key| self.get(key),
                Some(&self.exe),
                |dir| {
                    let probe = dir.join("exclusive-test-probe");
                    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe)?;
                    drop(file);
                    std::fs::remove_file(probe)
                },
            )
        }

        fn home(&self) -> PathBuf {
            PathBuf::from(self.get("HOME").unwrap())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            // Only the directory successfully created by this fixture is owned for removal.
            std::fs::remove_dir_all(&self.root).unwrap();
        }
    }

    #[test]
    fn a_portable_copy_and_its_config_folder_are_refused_before_any_probe() {
        let fixture = Fixture::new();
        let stable_install = fixture.root.join("stable portable install");
        let stable_data = stable_install.join(PORTABLE_DIR);
        std::fs::create_dir_all(&stable_data).unwrap();
        std::fs::write(stable_install.join(PORTABLE_MARKER), b"owned portable fixture").unwrap();
        std::fs::write(stable_install.join("figcraft.exe"), b"portable copy, never run").unwrap();
        std::fs::write(stable_data.join("state.json"), b"stable settings must not change").unwrap();
        for candidate in [&stable_data, &stable_data.join("nested nightly")] {
            let probed = std::cell::Cell::new(false);
            let result = validate(
                candidate,
                |key| fixture.get(key),
                Some(&fixture.exe),
                |_| {
                    probed.set(true);
                    Ok(())
                },
            );
            assert!(result.is_err(), "a different portable install is not a private Nightly profile");
            assert!(!probed.get(), "reject portable data before a writable probe");
            assert!(!stable_data.join("nested nightly").exists());
            assert_eq!(std::fs::read(stable_data.join("state.json")).unwrap(), b"stable settings must not change");
        }
        let private = fixture.root.join("figcraft-data-backup/nightly");
        assert!(fixture.check(&private).is_ok(), "a merely similar name is not a portable copy");
    }

    #[test]
    fn the_stable_settings_folder_and_its_ancestors_are_refused() {
        let fixture = Fixture::new();
        // The stable build resolves `%APPDATA%\DESIGN-S` (`services::platform_dir`).
        let stable = fixture.root.join("roaming/DESIGN-S");
        std::fs::create_dir_all(&stable).unwrap();
        std::fs::write(stable.join("state.json"), b"stable settings").unwrap();
        for root in [stable.clone(), stable.join("nightly")] {
            let calls = std::cell::Cell::new(0);
            let result = validate(
                &root,
                |key| fixture.get(key),
                Some(&fixture.exe),
                |_| {
                    calls.set(calls.get() + 1);
                    Ok(())
                },
            );
            assert!(result.unwrap_err().contains("overlap"));
            assert_eq!(calls.get(), 0);
        }
        assert_eq!(std::fs::read(stable.join("state.json")).unwrap(), b"stable settings");
    }

    #[test]
    fn overlap_check_handles_ancestor_descendant_and_prefix_lookalikes() {
        let fixture = Fixture::new();
        let root = fixture.home().join("nightly/profiles/figcraft");
        assert!(overlaps(&root, &root.join("Recovery")));
        assert!(overlaps(&root.join("Recovery"), &root));
        assert!(!overlaps(&root, &root.with_file_name("figcraft-other")));
    }

    #[test]
    fn windows_roaming_local_and_install_fences_remain_active() {
        let fixture = Fixture::new();
        for key in ["APPDATA", "LOCALAPPDATA"] {
            let stable = PathBuf::from(fixture.get(key).unwrap()).join("DESIGN-S");
            assert!(fixture.check(&stable.join("nightly")).unwrap_err().contains("overlap"));
            assert!(!stable.exists());
        }
        assert!(fixture.check(&fixture.exe.parent().unwrap().join("profile")).is_err());
        assert!(fixture.check(&fixture.root.join("Launcher/profiles/figcraft")).is_ok());
    }

    #[test]
    fn windows_default_msi_install_folders_are_fenced() {
        let mut fixture = Fixture::new();
        let local = PathBuf::from(fixture.get("LOCALAPPDATA").unwrap());
        let per_user = local.join("Programs").join("ArtCraft").join("DESIGN-S");
        assert!(fixture.check(&per_user.join("nightly")).unwrap_err().contains("overlap"));
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            let base = fixture.root.join(format!("machine {key}"));
            fixture.env.insert(key.into(), base.clone().into_os_string());
            let machine = base.join("ArtCraft").join("DESIGN-S");
            assert!(fixture.check(&machine.join("nightly")).unwrap_err().contains("overlap"));
            assert!(!machine.exists());
        }
        let sibling = local.join("Programs").join("ArtCraft").join("ArtCraftLauncher").join("nightly").join("figcraft");
        assert!(fixture.check(&sibling).is_ok(), "the Launcher's own Programs sibling is not DESIGN-S's install");
    }

    #[test]
    fn a_marker_that_no_figcraft_copy_sits_beside_is_someone_elses_file() {
        let fixture = Fixture::new();
        let unrelated = fixture.root.join("user folder");
        std::fs::create_dir_all(&unrelated).unwrap();
        std::fs::write(unrelated.join(PORTABLE_MARKER), b"another app's marker").unwrap();
        assert!(fixture.check(&unrelated.join("Launcher/nightly/figcraft")).is_ok());
        // Beside a FigCraft executable, the same marker makes it a portable copy.
        std::fs::write(unrelated.join("figcraft.exe"), b"portable copy, never run").unwrap();
        assert!(fixture.check(&unrelated.join("nightly")).unwrap_err().contains("portable"));
    }

    #[test]
    fn a_leftover_write_probe_does_not_block_a_writable_profile() {
        let fixture = Fixture::new();
        let dir = fixture.home().join("nightly");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nightly-write-probe"), b"left by a killed run").unwrap();
        ensure_writable(&dir).unwrap();
        ensure_writable(&dir).unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["nightly-write-probe"], "only this attempt's own probe is removed");
    }

    #[test]
    fn non_directory_and_failed_write_probe_never_fall_back_to_stable() {
        let fixture = Fixture::new();
        let file = fixture.home().join("not-a-directory");
        std::fs::write(&file, b"do not replace me").unwrap();
        assert!(fixture.check(&file).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"do not replace me");
        let candidate = fixture.home().join("nightly");
        let calls = std::cell::Cell::new(0);
        let result = validate(
            &candidate,
            |key| fixture.get(key),
            Some(&fixture.exe),
            |_| {
                calls.set(calls.get() + 1);
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "injected write refusal"))
            },
        );
        assert!(result.unwrap_err().contains("not writable"));
        assert_eq!(calls.get(), 1);
        assert!(!fixture.root.join("roaming/DESIGN-S").exists());
    }
}
