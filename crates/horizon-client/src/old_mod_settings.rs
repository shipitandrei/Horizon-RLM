//! Horizon PE: the settings of a native mod of the older format (the Mods edition's fifteen).
//!
//! A mod keeps each setting as a file named by its key in its own folder
//! (`horizon-mods/.horizon-mod-data/<id>/`). The engine now reads and writes only a setting the
//! mod registered (`Registrar::register_setting`), which came after the older format: such a
//! mod registers none, so everything it kept was dropped without a word and read back as
//! nothing, and every setting was its default again at the next start (issue 16). Its keys go
//! to the same files as ever through here (game/starling/native_compat.rs).
use std::fs;
use std::path::{Path, PathBuf};

/// The folder mod `mod_id` keeps its settings in, under the game folder `game_dir`: the one the
/// engine gives a mod (`native_data_dir`).
pub fn folder(game_dir: &Path, mod_id: &str) -> PathBuf {
    game_dir
        .join(crate::mod_list::DIR)
        .join(".horizon-mod-data")
        .join(mod_id)
}

/// Whether `key` names a file of the folder itself: letters, digits, `_`, `-` and `.`, not
/// starting with a dot, so no key reaches out of the mod's folder.
pub fn plain_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The setting `key` as kept in `folder`, without the space around it.
pub fn read(folder: &Path, key: &str) -> Option<String> {
    if !plain_key(key) {
        return None;
    }
    let value = fs::read_to_string(folder.join(key)).ok()?;
    Some(value.trim().to_owned())
}

/// Keeps the setting `key` in `folder`, made when missing. False when it could not be kept.
pub fn store(folder: &Path, key: &str, value: &str) -> bool {
    plain_key(key)
        && fs::create_dir_all(folder)
            .and_then(|()| fs::write(folder.join(key), value))
            .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_kept_is_there_at_the_next_start() {
        let game = std::env::temp_dir().join(format!("old-mod-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&game);
        let zoom = folder(&game, "zoom");
        assert!(zoom.ends_with("zoom") && zoom.starts_with(&game));
        // Nothing kept yet: the mod uses its default.
        assert_eq!(read(&zoom, "zoom"), None);
        assert!(store(&zoom, "zoom", "4.5\n"));
        assert!(store(&zoom, "profile.0", "a\nb"));
        assert!(store(&zoom, "saved_profile_2", ""));
        // Read again from the files, as a new start does.
        assert_eq!(read(&folder(&game, "zoom"), "zoom").as_deref(), Some("4.5"));
        assert_eq!(read(&zoom, "profile.0").as_deref(), Some("a\nb"));
        assert_eq!(read(&zoom, "saved_profile_2").as_deref(), Some(""));
        // Another mod's folder has none of it.
        assert_eq!(read(&folder(&game, "jade"), "zoom"), None);
        let _ = fs::remove_dir_all(&game);
    }

    #[test]
    fn a_key_never_leaves_the_mods_folder() {
        for key in ["", ".", "..", "../zoom", "a/b", "a\\b", ".hidden", "c:x"] {
            assert!(!plain_key(key), "{key:?}");
        }
        assert!(!plain_key(&"k".repeat(65)));
        for key in ["zoom", "overlay_alpha", "config.json", "profile_name_3"] {
            assert!(plain_key(key), "{key:?}");
        }
        let game = std::env::temp_dir().join(format!("old-mod-keys-{}", std::process::id()));
        assert!(!store(&folder(&game, "zoom"), "../escaped", "x"));
        assert_eq!(read(&folder(&game, "zoom"), "../escaped"), None);
        assert!(!game.exists());
    }
}
