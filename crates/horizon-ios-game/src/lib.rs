//! iOS engine entry point, also exported for embedding in the Amethyst application.

#[cfg(target_os = "ios")]
mod app;
#[cfg(target_os = "ios")]
mod built_mods;
#[cfg(target_os = "ios")]
mod dns;

/// Start Horizon's UIKit event loop. This owns `UIApplicationMain`; the app's
/// configured AppDelegate and SceneDelegate remain the host application's.
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn horizon_start() {
    app::main();
}
