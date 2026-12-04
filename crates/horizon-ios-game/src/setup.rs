//! The game's download and preparation, run before the engine starts so that Amethyst's own UI
//! (its progress pill) shows them.
//!
//! In the Amethyst host the launcher is the first screen and the engine only starts once the
//! player taps Play. The official files (`accounts::download_files`) and the prepared resources
//! (`preparer`) are process-wide state with no window of their own, so Amethyst drives them from
//! here, shows them itself, and only then asks the engine to start (`horizon_launch_game`). The
//! engine then finds its resources in place and never draws a setup of its own.
use horizon_client::accounts::{self, Files, State};
use horizon_client::preparer::{self, Stage};
use serde_json::json;
use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

struct Layout {
    private: PathBuf,
    resources: PathBuf,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

/// The archives the engine's own preflight (`App::start_game`) asks for.
const ARCHIVES: [&str; 3] = ["engine-data.zip", "lowbudget.zip", "StarlingVisuals.zip"];

/// Remember where the app keeps its files. `app::main` calls this once, with the arguments the
/// engine is started with, so both read the same `--resources` folder.
pub(crate) fn configure(private: &Path, args: &[String]) {
    let resources = args
        .windows(2)
        .rev()
        .find(|pair| pair[0] == "--resources")
        .map_or_else(|| private.join("resources"), |pair| PathBuf::from(&pair[1]));
    let _ = LAYOUT.set(Layout {
        private: private.to_owned(),
        resources,
    });
}

/// Where the setup is, for the host's progress UI.
struct Snapshot {
    state: &'static str,
    title: String,
    detail: String,
    /// 0 to 1, or -1 when only the stage is known.
    progress: f64,
    downloaded: u64,
    total: u64,
    missing: Vec<&'static str>,
}

impl Snapshot {
    fn new(state: &'static str, title: &str, detail: impl Into<String>, progress: f64) -> Self {
        Self {
            state,
            title: title.to_owned(),
            detail: detail.into(),
            progress,
            downloaded: 0,
            total: 0,
            missing: Vec::new(),
        }
    }

    fn ready() -> Self {
        Self::new("ready", "Game files ready", "Starting Minecraft…", 1.0)
    }

    fn failed(message: String) -> Self {
        Self::new("failed", "Minecraft setup failed", message, -1.0)
    }

    fn unpacking() -> Self {
        Self::new(
            "preparing",
            "Preparing Minecraft",
            "Unpacking and arranging the game files.",
            -1.0,
        )
    }
}

/// The archives the engine's preflight would not accept (missing, or not a ZIP): looked for in
/// the imported folder first, then in the app's bundle, as `App::start_game` does.
fn missing_archives(private: &Path) -> Vec<&'static str> {
    let imported = private.join("assets");
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("assets")));
    ARCHIVES
        .into_iter()
        .filter(|name| {
            let imported_path = imported.join(name);
            let selected = if imported_path.is_file() {
                Some(imported_path)
            } else {
                bundled
                    .as_ref()
                    .map(|dir| dir.join(name))
                    .filter(|path| path.is_file())
            };
            !selected.is_some_and(|path| crate::app::looks_like_zip(&path))
        })
        .collect()
}

/// Read the counter from a preparer status line. The preparer uses several forms, including
/// `Preparing blocks: 30/60`, `Control textures: 30/60`, and `30 of 60 files`.
fn preparation_counters(line: &str) -> Option<(u64, u64)> {
    let value = line
        .rsplit_once(':')
        .map_or(line, |(_, value)| value)
        .trim();
    let (done, total) = value
        .split_once('/')
        .or_else(|| value.strip_suffix(" files").and_then(|v| v.rsplit_once(" of ")))?;
    Some((done.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// The preparer's counters as a fraction. Descriptive status lines stay indeterminate (-1).
fn preparation_progress(line: &str) -> f64 {
    let Some((done, total)) = preparation_counters(line) else {
        return -1.0;
    };
    if total == 0 {
        -1.0
    } else {
        (done.min(total) as f64 / total as f64).clamp(0.0, 1.0)
    }
}

/// Preparation counters are always named work-item counts, never byte sizes. Keep even very
/// large counters as counts; the download stage has its own byte-size formatter elsewhere.
fn preparation_detail(line: &str) -> String {
    let Some((done, total)) = preparation_counters(line) else {
        return line.to_owned();
    };
    let label = line.rsplit_once(':').map(|(label, _)| label.trim());
    label.map_or_else(
        || format!("{done} of {total}"),
        |name| format!("{name}: {done} of {total}"),
    )
}

/// One step of the setup, as the engine's loading screen takes it (`Loading::poll_setup`) but
/// with no window: the files fetched once an account is active, prepared once they are there,
/// and done when the prepared resources are in place. Safe to call as often as the host likes.
fn advance(layout: &Layout) -> Snapshot {
    // The engine checks these first, whatever else is in place.
    let missing = missing_archives(&layout.private);
    if !missing.is_empty() {
        let mut snapshot = Snapshot::new(
            "needs_assets",
            "Game data needed",
            "Choose the game data archives to continue.",
            -1.0,
        );
        snapshot.missing = missing;
        return snapshot;
    }
    match preparer::stage() {
        Stage::Done => {
            preparer::clear();
            return Snapshot::ready();
        }
        Stage::Failed(message) => return Snapshot::failed(message),
        Stage::Unpacking => return Snapshot::unpacking(),
        Stage::Preparing(line) => {
            let progress = preparation_progress(&line);
            return Snapshot::new(
                "preparing",
                "Preparing Minecraft",
                preparation_detail(&line),
                progress,
            );
        }
        Stage::Java(done, total, _) => {
            let progress = if total > 0 {
                (done.min(total) as f64 / total as f64).clamp(0.0, 1.0)
            } else {
                -1.0
            };
            return Snapshot::new(
                "preparing",
                "Preparing Minecraft",
                "Fetching the Java runtime…",
                progress,
            );
        }
        Stage::Idle => {}
    }
    // Game files laid out by another version of the app are laid out again, as the engine's
    // start would find out (game.rs), so it never meets a setup of its own.
    preparer::retire_other_tables(&layout.resources);
    if layout.resources.join("horizon-resources.json").is_file() {
        return Snapshot::ready();
    }
    match accounts::files() {
        Files::Ready => {
            preparer::start(layout.resources.clone());
            Snapshot::unpacking()
        }
        Files::Checking => Snapshot::new(
            "checking",
            "Checking game files",
            "Checking the installed game data.",
            -1.0,
        ),
        Files::Downloading(progress) => {
            let fraction = if progress.bytes_total > 0 {
                (progress.bytes as f64 / progress.bytes_total as f64).clamp(0.0, 1.0)
            } else {
                -1.0
            };
            let detail = if progress.bytes_total > 0 {
                format!(
                    "{} of {} MB",
                    progress.bytes / 1_000_000,
                    progress.bytes_total / 1_000_000
                )
            } else {
                "Downloading required game files…".to_owned()
            };
            let mut snapshot = Snapshot::new("downloading", "Downloading Minecraft", detail, fraction);
            snapshot.downloaded = progress.bytes;
            snapshot.total = progress.bytes_total;
            snapshot
        }
        Files::Failed(message) => Snapshot::failed(message),
        Files::Missing => match accounts::state() {
            // The host has activated the player's profile before it got here: the same verified
            // files for an online or an offline profile.
            State::SignedIn(_) | State::OfflineProfile(_) => {
                accounts::download_files();
                Snapshot::new(
                    "checking",
                    "Checking game files",
                    "Checking the installed game data.",
                    -1.0,
                )
            }
            _ => Snapshot::new(
                "account",
                "Waiting for your account",
                "Activating the selected account…",
                -1.0,
            ),
        },
    }
}

fn to_c_string(snapshot: &Snapshot) -> *mut c_char {
    let value = json!({
        "state": snapshot.state,
        "title": snapshot.title,
        "detail": snapshot.detail,
        "progress": snapshot.progress,
        "downloaded": snapshot.downloaded,
        "total": snapshot.total,
        "missing": snapshot.missing,
    });
    // JSON escapes any NUL, so this only fails on a string that cannot happen.
    CString::new(value.to_string()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Advance the setup one step and return where it stands, as JSON the host frees with
/// `horizon_account_string_free`: `state` is one of `checking`, `downloading`, `preparing`,
/// `account`, `needs_assets` (with `missing`), `ready` or `failed`.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_setup_state_json() -> *mut c_char {
    let snapshot = match LAYOUT.get() {
        Some(layout) => advance(layout),
        None => Snapshot::failed("Horizon's folders were not initialized.".to_owned()),
    };
    to_c_string(&snapshot)
}

/// Start again what failed (the download, or the preparing), as the setup's "Try again" does.
/// Whether there was anything to start.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_setup_retry() -> bool {
    let Some(layout) = LAYOUT.get() else {
        return false;
    };
    match (preparer::stage(), accounts::files()) {
        (Stage::Failed(_) | Stage::Idle, Files::Ready) => {
            preparer::start(layout.resources.clone());
        }
        (_, Files::Failed(_)) => accounts::download_files(),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{preparation_detail, preparation_progress};

    #[test]
    fn large_preparation_counters_remain_work_item_counts() {
        assert_eq!(
            preparation_detail("192732/283838"),
            "192732 of 283838"
        );
    }

    #[test]
    fn preparation_named_counters_remain_counts() {
        assert_eq!(
            preparation_detail("Preparing blocks: 30/60"),
            "Preparing blocks: 30 of 60"
        );
        assert_eq!(
            preparation_detail("Control textures: 30/60"),
            "Control textures: 30 of 60"
        );
    }

    #[test]
    fn preparation_counter_fraction_handles_named_and_file_forms() {
        assert!(
            (preparation_progress("Preparing blocks: 30/60") - 0.5).abs()
                < f64::EPSILON
        );
        assert!(
            (preparation_progress("30 of 60 files") - 0.5).abs() < f64::EPSILON
        );
        assert_eq!(preparation_progress("Starting Java"), -1.0);
    }
}
