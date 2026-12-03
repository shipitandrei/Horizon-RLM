//! The app's start, and the event loop's handler: the game, while one runs.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::WindowId;

#[cfg(feature = "amethyst-host")]
unsafe extern "C" {
    #[link_name = "RLMLauncher_returnToLauncher"]
    fn amethyst_return_to_launcher();
    #[link_name = "RLMLauncher_showRestartNotice"]
    fn amethyst_show_restart_notice();
    #[link_name = "RLMLauncher_showHorizonLaunchError"]
    fn amethyst_show_launch_error(message: *const std::ffi::c_char);
    #[link_name = "RLMLauncher_requestAssetImport"]
    fn amethyst_request_asset_import();
}

static GAME_LAUNCH_PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();

/// Called by Amethyst when the player taps Play. It only queues work; all game and UIKit
/// operations still happen on winit's main-thread event loop.
#[cfg(feature = "amethyst-host")]
fn looks_like_zip(path: &Path) -> bool {
    use std::io::Read;
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    if metadata.len() < 22 { return false; }
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut signature = [0u8; 4];
    if file.read_exact(&mut signature).is_err() { return false; }
    signature == [b'P', b'K', 3, 4]
        || signature == [b'P', b'K', 5, 6]
        || signature == [b'P', b'K', 7, 8]
}

#[cfg(feature = "amethyst-host")]
fn report_launch_error(message: &str) {
    use std::ffi::CString;
    log::error!("Horizon launch: {message}");
    if let Ok(message) = CString::new(message) {
        // The bridge presents the error on the main queue; keep the CString alive for this call.
        unsafe { amethyst_show_launch_error(message.as_ptr()); }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_launch_game() {
    match GAME_LAUNCH_PROXY.get() {
        Some(proxy) => {
            if proxy.send_event(()).is_err() {
                #[cfg(feature = "amethyst-host")]
                report_launch_error("The Horizon event loop has already stopped. Fully close and reopen RLMLauncher.");
                #[cfg(not(feature = "amethyst-host"))]
                eprintln!("Horizon launch: the event loop has already stopped");
            }
        }
        None => {
            #[cfg(feature = "amethyst-host")]
            report_launch_error("The Horizon event loop was not initialized when Play was tapped.");
            #[cfg(not(feature = "amethyst-host"))]
            eprintln!("Horizon launch: the event loop proxy is not initialized");
        }
    }
}

/// Native Amethyst control entry points. The game loop applies these to Horizon's own pad.
fn wake_horizon_input(input: horizon_client::game::AmethystInput) {
    horizon_client::game::queue_amethyst_input(input);
    if let Some(proxy) = GAME_LAUNCH_PROXY.get() {
        let _ = proxy.send_event(());
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_stick(x: f32, y: f32) {
    wake_horizon_input(horizon_client::game::AmethystInput::Stick(
        x.clamp(-1.0, 1.0),
        y.clamp(-1.0, 1.0),
    ));
}

/// Supplies the physical right-stick position to Horizon's native controller look path.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_look(x: f32, y: f32) {
    wake_horizon_input(horizon_client::game::AmethystInput::Look(
        x.clamp(-1.0, 1.0),
        y.clamp(-1.0, 1.0),
    ));
}

/// Button IDs: 0 jump, 1 sprint, 2 attack, 3 use, 4 players, 5 sneak.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_button(button: u32, down: bool) {
    use horizon_client::game::AmethystInput as Input;
    let input = match button {
        0 => Input::Jump(down),
        1 => Input::Sprint(down),
        2 => Input::Attack(down),
        3 => Input::Use(down),
        4 => Input::Players(down),
        5 => Input::Sneak(down),
        _ => return,
    };
    wake_horizon_input(input);
}

/// Injects an Amethyst GLFW keycode into Horizon's normal Winit keyboard/keybinding path.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_key(keycode: i32, down: bool) {
    if keycode <= 0 {
        return;
    }
    wake_horizon_input(horizon_client::game::AmethystInput::Key(keycode, down));
}

/// Commits UTF-8 text from Amethyst's iOS keyboard into Horizon's text-input path.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_text(text: *const std::ffi::c_char) {
    let Some(text) = account_input(text) else {
        return;
    };
    for character in text.chars() {
        wake_horizon_input(horizon_client::game::AmethystInput::Text(character as u32));
    }
}

/// Moves the native pointer in physical Winit window pixels.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_mouse_move(x: f64, y: f64) {
    wake_horizon_input(horizon_client::game::AmethystInput::CursorMoved(x, y));
}

/// Relative mouse motion in physical pixels; applied only while Horizon has captured input.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_mouse_motion(x: f64, y: f64) {
    wake_horizon_input(horizon_client::game::AmethystInput::MouseMotion(x, y));
}

/// GLFW mouse button index (0 left, 1 right, 2 middle, 3+ auxiliary).
#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_mouse_button(button: i32, down: bool) {
    wake_horizon_input(horizon_client::game::AmethystInput::MouseButton(button, down));
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_scroll(x: f32, y: f32) {
    wake_horizon_input(horizon_client::game::AmethystInput::Scroll(x, y));
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_control_tap(button: u32) {
    use horizon_client::game::AmethystInput as Input;
    let input = match button {
        0 => Input::Inventory,
        1 => Input::Drop,
        2 => Input::Offhand,
        3 => Input::Pause,
        4 => Input::Camera,
        5 => Input::Chat,
        6 => Input::Pick,
        _ => return,
    };
    wake_horizon_input(input);
}

/// The stack every event-loop callback runs on, and how much of it must be left before one.
/// The desktop's and Android's main threads reserve 136 MiB from 0.9.0 (horizon-guest-stack, for
/// wasm mods, which iOS does not run); 64 MiB is address space only, used as far as the game goes
/// (built-in mods run on it), and the same as the integrated server's thread here.
const GAME_STACK: usize = 64 << 20;
const GAME_STACK_LEFT: usize = 8 << 20;

/// The mark that says this program is the game, kept in it as the desktop's main.rs keeps it
/// (horizon-official).
static GAME_IDENTITY: [u8; horizon_mod_package::game_identity::MARK.len()] =
    horizon_mod_package::game_identity::MARK;

/// What the desktop's mod host installs before the engine starts (horizon-mod-host's
/// `main_with`), in its order, as Starling's Android library does (android_lib.rs
/// `install_platform`): the engine's seal, the mods' instrumentation, the engine platform socket
/// (packages, registration data, parts, profiler) and the render points. Without these the game
/// stops at its first mod guard ("engine platform socket is not installed").
fn install_platform() -> Result<(), String> {
    horizon_engine_slots::install_seal(mod_points::__private::seal)
        .map_err(|error| format!("engine seal: {error}"))?;
    mod_platform::__private::initialize()
        .map_err(|error| format!("mod instrumentation is unavailable: {error}"))?;
    horizon_engine_slots::install_platform(horizon_engine_slots::Platform {
        install_packages: mod_platform::__private::install_packages,
        install_registration_data: mod_platform::__private::install_registration_data,
        install_parts: mod_platform::__private::install_parts,
        profiler_is_enabled: mod_platform::__private::profiler::is_enabled,
        profiler_start: mod_platform::__private::profiler::start,
        profiler_stop: mod_platform::__private::profiler::stop,
        profiler_summary: mod_platform::__private::profiler::summary,
        profiler_firefox_profile: mod_platform::__private::profiler::firefox_profile,
    })
    .map_err(|error| error.to_string())?;
    mod_render::render::install();
    Ok(())
}

fn on_game_stack<R>(callback: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(GAME_STACK_LEFT, GAME_STACK, callback)
}

/// The game folder (Documents) and the private one (Library/Application Support/Starling).
fn folders() -> (PathBuf, PathBuf) {
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    (
        home.join("Documents"),
        home.join("Library/Application Support/Starling"),
    )
}

/// Standard error, which iOS sends nowhere a player can read, into the game folder's
/// `logs/stderr.log` (the last run's kept as `previous-stderr.log`): what a crash leaves there (a
/// panic, a native abort's message) reaches a bug report.
fn capture_stderr(home: &Path) {
    use std::os::fd::AsRawFd;
    let dir = home.join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::rename(dir.join("stderr.log"), dir.join("previous-stderr.log"));
    if let Ok(file) = std::fs::File::create(dir.join("stderr.log")) {
        // SAFETY: both descriptors are open; dup2 points standard error at the file, which stays
        // open through it once `file` closes its own descriptor.
        unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) };
    }
}

/// The game's command line and environment, as Android's (android.rs `command_line`):
/// `--resources` in the private folder, then `horizon-args.txt` there, which may override it: one
/// argument per line, or `NAME=value` for an environment variable.
fn command_line(private: &Path) -> (Vec<String>, Vec<(String, String)>) {
    let mut args = vec![
        "--resources".to_owned(),
        private.join("resources").display().to_string(),
    ];
    let mut env = Vec::new();
    let text = std::fs::read_to_string(private.join("horizon-args.txt")).unwrap_or_default();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.split_once('=') {
            Some((name, value))
                if !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') =>
            {
                env.push((name.to_owned(), value.to_owned()))
            }
            _ => args.push(line.to_owned()),
        }
    }
    (args, env)
}

/// The RAM limit Starling's governor keeps the game under (ram_limit.rs: far terrain off, then a
/// lower render distance, before the game would hold more), in MiB: 85% of what iOS lets this
/// app hold, which iOS enforces by ending the app without a word. Empty when iOS doesn't say.
fn ram_limit_mb() -> String {
    // What the app holds now (its start: little), and what iOS lets it take beyond that.
    let held = 64 << 20;
    horizon_gamecontroller::available_memory()
        .filter(|&available| available > 0)
        .map_or_else(String::new, |available| {
            (((available + held) / 100 * 85) >> 20).to_string()
        })
}

pub fn main() {
    eprintln!("[BOOT] Horizon host entry reached");
    std::hint::black_box(&GAME_IDENTITY);
    let (home, private) = folders();
    if let Err(error) = std::fs::create_dir_all(&home) {
        eprintln!("[BOOT] Could not create game directory {}: {error}", home.display());
        #[cfg(feature = "amethyst-host")]
        report_launch_error(&format!("Could not create Horizon's game directory: {error}"));
        return;
    }
    if let Err(error) = std::fs::create_dir_all(&private) {
        eprintln!("[BOOT] Could not create private directory {}: {error}", private.display());
        #[cfg(feature = "amethyst-host")]
        report_launch_error(&format!("Could not create Horizon's private directory: {error}"));
        return;
    }
    eprintln!("[BOOT] Directories ready; stderr log: {}/logs/stderr.log", home.display());
    capture_stderr(&home);
    let (args, env) = command_line(&private);
    let ram_limit = ram_limit_mb();
    // SAFETY: no other thread of this program runs yet; the game reads these from its threads
    // afterwards.
    unsafe {
        std::env::set_var("HORIZON_HOME", &home);
        std::env::set_var("HORIZON_PRIVATE", &private);
        for (name, value) in &env {
            std::env::set_var(name, value);
        }
        // As Starling's Android app: no telemetry unless the test arguments ask, and no Discord
        // on a phone.
        for (name, value) in [
            ("HORIZON_TELEMETRY_URL", "off"),
            ("HORIZON_NO_DISCORD", "1"),
            ("HORIZON_MEMORY_LIMIT_MB", ram_limit.as_str()),
        ] {
            if std::env::var_os(name).is_none() && !value.is_empty() {
                std::env::set_var(name, value);
            }
        }
    }
    if let Err(e) = std::env::set_current_dir(&home) {
        eprintln!("Horizon: cannot enter {}: {e}", home.display());
    }
    // Before the game makes a sound: music from another app plays on beside it.
    if !horizon_gamecontroller::audio_session::play_beside_others() {
        eprintln!("Horizon: the audio session is not shared: other apps' sound will stop");
    }
    eprintln!("[BOOT] Installing Horizon iOS platform services");
    horizon_client::ios::install();
    horizon_protocol::install_system_srv_lookup(crate::dns::query_srv);
    horizon_client::ios::set_args(args);
    // Options > Diagnostics, as Android's: the session's checkpoints, from the start.
    if let Err(error) = horizon_client::diagnostics::initialize(
        &private,
        serde_json::json!({"abi": std::env::consts::ARCH, "system": "ios"}),
    ) {
        eprintln!("Horizon: could not initialize diagnostics: {error}");
    }
    // The engine's seal, the mods' instrumentation and platform socket, before anything
    // registers: once a process.
    eprintln!("[BOOT] Installing engine/mod platform hooks");
    if let Err(error) = install_platform() {
        eprintln!("[BOOT] Platform hook installation failed: {error}");
        #[cfg(feature = "amethyst-host")]
        report_launch_error(&format!("Horizon platform initialization failed: {error}"));
        return;
    }
    // Play with Friends' joining side: without it no invite code joins, and the title's Friends
    // button stays off. The desktop's program registers it too (horizon-official).
    if let Err(error) = horizon_hooks::register(&horizon_friends::game::HOOKS) {
        eprintln!("Horizon: Play with Friends did not register: {error}");
    }
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(e) => {
            eprintln!("Horizon: no event loop: {e}");
            #[cfg(feature = "amethyst-host")]
            report_launch_error(&format!("Horizon could not create its iOS event loop: {e}"));
            return;
        }
    };
    let _ = GAME_LAUNCH_PROXY.set(event_loop.create_proxy());
    eprintln!("[BOOT] Winit event loop ready; waiting for Amethyst Play");
    let mut app = App {
        home,
        private,
        game: None,
        started: false,
        closing: false,
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("Horizon: the event loop failed: {e}");
        #[cfg(feature = "amethyst-host")]
        report_launch_error(&format!("Horizon event loop stopped unexpectedly: {e}"));
    }
}

/// The event loop's handler.
struct App {
    home: PathBuf,
    private: PathBuf,
    /// The game Starling's start made, while it runs.
    game: Option<Box<dyn ApplicationHandler>>,
    /// The engine has been started once; its process-wide registries currently prevent a second start.
    started: bool,
    /// The game ended to start again, which takes a new process: the app closes once the
    /// notice that says so is answered.
    closing: bool,
}

impl App {
    /// Starling's start, as the desktop binary's `main` makes it, up to the game it hands over.
    fn start_game(&mut self, event_loop: &ActiveEventLoop) -> bool {
        eprintln!("[BOOT] Play event received; checking required assets");
        #[cfg(feature = "amethyst-host")]
        {
            let imported = self.private.join("assets");
            let bundled = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("assets")));
            let required = ["engine-data.zip", "lowbudget.zip", "StarlingVisuals.zip"];
            let mut invalid = Vec::new();
            for name in required {
                let imported_path = imported.join(name);
                let bundled_path = bundled.as_ref().map(|dir| dir.join(name));
                let selected = if imported_path.is_file() {
                    Some(imported_path)
                } else {
                    bundled_path.filter(|path| path.is_file())
                };
                match selected {
                    Some(path) if looks_like_zip(&path) => {
                        let source = if path.starts_with(&imported) { "imported" } else { "bundled" };
                        eprintln!("[ASSETS] Verified ZIP signature: {name} ({source}, {} bytes)",
                            std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
                    }
                    Some(path) => {
                        eprintln!("[ASSETS] Invalid ZIP archive: {}", path.display());
                        invalid.push(name);
                    }
                    None => invalid.push(name),
                }
            }
            if !invalid.is_empty() {
                eprintln!("[ASSETS] Missing or invalid archives: {}. Opening importer.", invalid.join(", "));
                log::warn!("Horizon: required archives missing or invalid: {}", invalid.join(", "));
                unsafe { amethyst_request_asset_import(); }
                return false; // safe to retry: the engine hasn't been initialized
            }
            eprintln!("[ASSETS] Required archives pass preflight");
        }
        eprintln!("[ENGINE] Starting Horizon entry preparation");
        let (home, private) = (self.home.clone(), self.private.clone());
        let game = on_game_stack(|| {
            horizon_client::entry::set_after_log(move || {
                log::info!(
                    "Horizon: iOS, game folder {}, private files {}, arguments {:?}",
                    home.display(),
                    private.display(),
                    horizon_client::ios::args()
                );
                // Read from the app's bundle (`assets/`), as Android's from the APK.
                horizon_client::preparer::put_shader_pack(&home);
                // Amethyst-hosted iOS uses its native account selection. Standalone Horizon
                // retains its own account-resume flow.
                #[cfg(not(feature = "amethyst-host"))]
                horizon_client::accounts::resume();
            });
            // The code mods are the ones this app was built with (iOS runs no code it did not
            // ship with), loaded as the desktop's mod host loads the ones beside its program.
            let (entries, slots, native) = crate::built_mods::built();
            eprintln!("[ENGINE] Preparing launch options and entering engine startup");
            horizon_client::entry::start(
                native,
                move |native, launch| horizon_mod_host::load_code(entries, &slots, native, launch),
                horizon_mod_host::code_runtime(),
                horizon_client::entry::prepare(),
            );
            eprintln!("[ENGINE] Engine entry returned; checking iOS game handoff");
            horizon_client::ios::started_game()
        });
        let Some(mut game) = game else {
            let why = horizon_client::ios::take_failure()
                .unwrap_or_else(|| "the game ended before it started".to_owned());
            eprintln!("[ENGINE] Game handoff failed: {why}");
            log::error!("Horizon: {why}");
            #[cfg(feature = "amethyst-host")]
            report_launch_error(&why);
            return true; // one-shot engine initialization may already have sealed registries
        };
        on_game_stack(|| {
            game.new_events(event_loop, StartCause::Init);
            game.resumed(event_loop);
        });
        self.game = Some(game);
        eprintln!("[ENGINE] Game handler installed in Winit event loop");
        true
    }

    /// After each callback: a game that asked to end (Quit) or to start again ends here, saving
    /// what it holds, as the desktop's does when its loop returns. One that asked to end closes
    /// the app with it.
    fn after_callback(&mut self, event_loop: &ActiveEventLoop) {
        let exit = winit::platform::ios::take_exit_request();
        let restart = horizon_client::ios::take_restart();
        if !exit && !restart {
            return;
        }
        if let Some(mut game) = self.game.take() {
            on_game_stack(|| {
                game.exiting(event_loop);
                drop(game);
            });
        }
        // The game ended as it meant to: its hooks hear it, the recording stops and the
        // session is marked clean.
        horizon_client::ios::game_ended();
        horizon_client::performance::stop();
        if !restart {
            horizon_client::diagnostics::finish();
        }
        if restart {
            // The engine registers its mods and seals its tables once a process, so starting
            // again takes a new one, as Android's restart of its activity is. iOS starts no app
            // for another: the player opens it again, and the game goes on from what it left
            // for its next start (the world it was opening, game/starling/world_content.rs).
            log::info!("Horizon: the game ended to start again: asking to reopen the app");
            log::logger().flush();
            // Amethyst owns application-level notices. Horizon does not present its own alert;
            // it requests the host's native restart notice. Standalone Horizon keeps `notice`.
            #[cfg(feature = "amethyst-host")]
            unsafe {
                amethyst_show_restart_notice();
            }
            #[cfg(not(feature = "amethyst-host"))]
            {
                let name = horizon_client::APP_NAME;
                let shown = horizon_gamecontroller::notice(
                    &horizon_client::lang::get_or("pocket.restart.title", "Open %s again")
                        .replace("%s", name),
                    &horizon_client::lang::get_or(
                        "pocket.restart.message",
                        "Your game is saved. %s has to start again to go on, and iOS lets no app \
                         open itself: tap OK, then open %s again.",
                    )
                    .replace("%s", name),
                    &horizon_client::lang::get_or("gui.ok", "OK"),
                );
                if !shown {
                    std::process::exit(0);
                }
            }
            self.closing = true;
        } else {
            // In the Amethyst host, quitting Minecraft returns to the launcher. The
            // Horizon window is dropped above; make Amethyst's existing window active again.
            #[cfg(feature = "amethyst-host")]
            unsafe {
                log::info!("Horizon: game ended; returning to the Amethyst launcher");
                log::logger().flush();
                amethyst_return_to_launcher();
            }
            // Standalone Horizon retains its original app-exit behavior.
            #[cfg(not(feature = "amethyst-host"))]
            {
                log::info!("Horizon: the game ended (Quit Game): closing the app");
                log::logger().flush();
                std::process::exit(0);
            }
        }
    }

    /// `callback` with the game on its stack, then what it asked for.
    fn with_game(
        &mut self,
        event_loop: &ActiveEventLoop,
        callback: impl FnOnce(&mut dyn ApplicationHandler),
    ) {
        if let Some(game) = self.game.as_deref_mut() {
            on_game_stack(|| callback(game));
            self.after_callback(event_loop);
        }
    }
}

impl ApplicationHandler for App {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.with_game(event_loop, |game| game.new_events(event_loop, cause));
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(feature = "amethyst-host")]
        {
            // The launcher is the first screen. Horizon only starts after Amethyst sends Play.
            self.with_game(event_loop, |game| game.resumed(event_loop));
        }
        #[cfg(not(feature = "amethyst-host"))]
        {
            // Standalone Horizon keeps its original behavior: start as soon as the app resumes.
            if !self.started {
                self.started = true;
                if let Some(rate) = horizon_gamecontroller::request_high_frame_rate() {
                    log::info!("Horizon: asked iOS for {rate} frames a second");
                }
                self.start_game(event_loop);
                self.after_callback(event_loop);
                return;
            }
            self.with_game(event_loop, |game| game.resumed(event_loop));
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: ()) {
        if self.game.is_none() {
            eprintln!("[BOOT] Received launch event; game handler is currently absent");
            if self.started {
                // The engine's registries are process-wide and are sealed on first start.
                // A second session needs a fresh process until that lifecycle is refactored.
                #[cfg(feature = "amethyst-host")]
                unsafe { amethyst_show_restart_notice(); }
                return;
            }
            self.started = true;
            if let Some(rate) = horizon_gamecontroller::request_high_frame_rate() {
                log::info!("Horizon: asked iOS for {rate} frames a second");
            }
            let engine_attempted = self.start_game(event_loop);
            if !engine_attempted {
                // Missing assets are a pre-engine condition; after import Play can retry safely.
                self.started = false;
            }
            self.after_callback(event_loop);
            return;
        }
        self.with_game(event_loop, |game| game.user_event(event_loop, event));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.with_game(event_loop, |game| game.window_event(event_loop, id, event));
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.with_game(event_loop, |game| game.device_event(event_loop, id, event));
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Files other apps handed this one ("Open in", the share sheet): into the import inbox,
        // which the game installs from.
        for file in winit::platform::ios::take_opened_files() {
            horizon_client::ios::put_in_inbox(&file.path);
        }
        if self.closing {
            // The notice was answered: the app closes, and its next start goes on.
            if !horizon_gamecontroller::presenting() {
                std::process::exit(0);
            }
            event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                std::time::Instant::now() + std::time::Duration::from_millis(100),
            ));
            return;
        }
        self.with_game(event_loop, |game| game.about_to_wait(event_loop));
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.with_game(event_loop, |game| game.suspended(event_loop));
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(mut game) = self.game.take() {
            on_game_stack(|| game.exiting(event_loop));
        }
    }

    /// iOS is short of memory: the allocators give back every free page now, before iOS ends
    /// the app for what they keep.
    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        log::warn!("Horizon: iOS is short of memory: freeing what the game does not use");
        horizon_threads::release_free_memory();
        self.with_game(event_loop, |game| game.memory_warning(event_loop));
    }
}

// Account-provider bridge used by RLMLauncher's native account picker. Credentials are passed
// directly to Horizon's existing Starling/Ely.by implementation and are never returned to ObjC.
fn account_input(value: *const std::ffi::c_char) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // SAFETY: callers provide NUL-terminated strings for the duration of this call.
    unsafe { std::ffi::CStr::from_ptr(value) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_ely_sign_in(
    username: *const std::ffi::c_char,
    password: *const std::ffi::c_char,
    otp: *const std::ffi::c_char,
) -> bool {
    let (Some(username), Some(password), Some(otp)) = (
        account_input(username),
        account_input(password),
        account_input(otp),
    ) else {
        return false;
    };
    horizon_client::accounts::sign_in_ely(username, password, otp);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_select(key: *const std::ffi::c_char) -> bool {
    let Some(key) = account_input(key) else {
        return false;
    };
    horizon_client::accounts::select(key);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_import_offline_profiles(names_json: *const std::ffi::c_char) -> bool {
    let Some(text) = account_input(names_json) else {
        return false;
    };
    let Ok(names) = serde_json::from_str::<Vec<String>>(&text) else {
        return false;
    };
    horizon_client::accounts::import_offline_profiles(names).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_add_offline(name: *const std::ffi::c_char) -> bool {
    let Some(name) = account_input(name) else {
        return false;
    };
    horizon_client::accounts::add_offline(name);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_remove(key: *const std::ffi::c_char) -> bool {
    let Some(key) = account_input(key) else {
        return false;
    };
    horizon_client::accounts::remove(key);
    true
}

/// A metadata-only snapshot for the native account list. No passwords, access tokens or
/// client tokens cross this boundary; those remain in Horizon's sealed SecretStore.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_state_json() -> *mut std::ffi::c_char {
    use horizon_client::accounts::State;
    let (state, message, active) = match horizon_client::accounts::state() {
        State::Offline => ("offline", String::new(), None),
        State::Resuming => ("resuming", "Checking saved account…".into(), None),
        State::Starting => ("starting", "Signing in to Ely.by…".into(), None),
        State::Progress(_) => ("progress", "Signing in to Ely.by…".into(), None),
        State::Code { .. } => ("code", "Waiting for sign-in…".into(), None),
        State::SignedIn(account) => ("signed_in", String::new(), Some(account)),
        State::OfflineProfile(name) => ("offline_profile", name, None),
        State::Failed(reason) => ("failed", horizon_client::lang::get(&reason), None),
    };
    let profiles = horizon_client::accounts::profiles();
    let accounts: Vec<serde_json::Value> = profiles.players().iter().map(|player| {
        match player {
            horizon_client::accounts::Player::Account(account) => serde_json::json!({
                "key": account.key(),
                "uuid": account.uuid,
                "name": account.name,
                "provider": match account.provider {
                    horizon_client::accounts::Provider::Microsoft => "microsoft",
                    horizon_client::accounts::Provider::Ely => "ely",
                },
                "skin": account.skin.as_ref().map(|(url, model)| serde_json::json!({"url": url, "model": model})),
            }),
            horizon_client::accounts::Player::Offline(name) => serde_json::json!({
                "key": format!("offline:{name}"),
                "name": name,
                "provider": "offline",
            }),
        }
    }).collect();
    let active = active.map(|account| serde_json::json!({
        "key": account.key(), "uuid": account.uuid, "name": account.name,
        "provider": match account.provider {
            horizon_client::accounts::Provider::Microsoft => "microsoft",
            horizon_client::accounts::Provider::Ely => "ely",
        }
    }));
    let value = serde_json::json!({
        "state": state,
        "message": message,
        "selected": profiles.selected,
        "active": active,
        "accounts": accounts,
    });
    let text = value.to_string();
    match std::ffi::CString::new(text) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn horizon_account_string_free(value: *mut std::ffi::c_char) {
    if !value.is_null() {
        // SAFETY: the pointer was returned by `CString::into_raw` above, exactly once.
        unsafe { drop(std::ffi::CString::from_raw(value)); }
    }
}

// ---------------------------------------------------------------------------
// Amethyst ownership bridge: headless backend state + controls. No UI is
// presented by Horizon here; Amethyst renders and drives. No new downloader
// or preparation pipeline is created; existing `accounts`/`preparer` backends
// are exposed. Credentials are never returned. These are no-ops if not called.
// ---------------------------------------------------------------------------

fn json_string(value: serde_json::Value) -> *mut std::ffi::c_char {
    match std::ffi::CString::new(value.to_string()) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Cancel an in-progress game-file download. What was fetched stays for a later resume;
/// automatic restart is suppressed until `horizon_request_download`. No UI. Backend preserved.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_cancel_download() {
    horizon_client::accounts::cancel_download();
}

/// Start (or resume) fetching the official game files using the existing backend downloader.
/// Amethyst owns the workflow; this only runs `accounts::download_files`. No UI.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_request_download() {
    horizon_client::accounts::request_download();
}

/// Genuine download backend state + progress as JSON. `state` is
/// `missing|checking|downloading|ready|failed`. When `downloading`, real
/// `files`,`files_total`,`bytes`,`bytes_total`,`downloaded_bytes` are present. No fabricated
/// values. Free with `horizon_engine_string_free`.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_download_state_json() -> *mut std::ffi::c_char {
    use horizon_client::accounts::{self, Files};
    match accounts::files() {
        Files::Missing => json_string(serde_json::json!({ "state": "missing" })),
        Files::Checking => json_string(serde_json::json!({ "state": "checking" })),
        Files::Ready => json_string(serde_json::json!({ "state": "ready" })),
        Files::Failed(e) => json_string(serde_json::json!({ "state": "failed", "error": e })),
        Files::Downloading(p) => json_string(serde_json::json!({
            "state": "downloading",
            "files": p.files,
            "files_total": p.files_total,
            "bytes": p.bytes,
            "bytes_total": p.bytes_total,
            "downloaded_bytes": p.downloaded_bytes,
        })),
    }
}

/// Genuine installation / preparation readiness as JSON. `ready` reflects real
/// `accounts::files()==Ready`, `preparer::stage()`, and `prepared_for_current_engine`. No
/// fabricated readiness. Free with `horizon_engine_string_free`.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_install_state_json() -> *mut std::ffi::c_char {
    let private = horizon_client::logging::private_home();
    let resources = private.join("resources");
    let files_ready = horizon_client::accounts::files() == horizon_client::accounts::Files::Ready;
    let stage = horizon_client::preparer::stage();
    let preparing = horizon_client::preparer::running();
    let prepared = horizon_client::preparer::prepared_for_current_engine(&resources);
    let prepare_failed = matches!(&stage, horizon_client::preparer::Stage::Failed(_));
    let ready = files_ready && prepared && !preparing && !prepare_failed;
    let minecraft_version = horizon_client::accounts::Pins::starling().version;
    json_string(serde_json::json!({
        "files_ready": files_ready,
        "prepared": prepared,
        "preparing": preparing,
        "prepare_failed": prepare_failed,
        "prepare_stage": format!("{stage:?}"),
        "ready": ready,
        "minecraft_version": minecraft_version,
        "resources_path": resources.display().to_string(),
    }))
}

/// Free a string returned by `horizon_download_state_json`/`horizon_install_state_json`.
#[unsafe(no_mangle)]
pub extern "C" fn horizon_engine_string_free(value: *mut std::ffi::c_char) {
    if !value.is_null() {
        // SAFETY: pointer was returned by `CString::into_raw` above, exactly once.
        unsafe { drop(std::ffi::CString::from_raw(value)); }
    }
}
