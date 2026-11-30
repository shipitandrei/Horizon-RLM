//! Standalone Horizon iOS executable. The Amethyst build calls the same exported entry point.

fn main() {
    #[cfg(target_os = "ios")]
    horizon_ios_game::horizon_start();
    #[cfg(not(target_os = "ios"))]
    eprintln!("horizon-ios-game is Horizon's iOS app: build it for aarch64-apple-ios");
}
