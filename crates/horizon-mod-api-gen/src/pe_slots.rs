//! Horizon PE: only the functions a build's mods patch get a replacement slot.
//!
//! The staging pass gives every eligible function of the game a slot: a check at its head that
//! every call pays, whether or not anything is installed there. That suits a desktop SDK, which
//! any mod may be built against later. An iPhone app is built with its mods chosen from a known
//! list, and fifteen thousand checks cost the world's tick about a twentieth of its time
//! (native-route-lab, 2026-11-29) for nothing: the functions those mods patch are a few hundred.
//!
//! `HORIZON_PE_SLOTS` names a file of function paths, one a line, as a mixin's `target` writes
//! them (type arguments and spaces are not compared; `#` starts a comment). With it set, the
//! points pass and the slots pass leave every other function of the game crate as the source has
//! it: no point, no slot, no check. Unset, staging is Horizon's own. The functions marked
//! `#[replaceable]` in the crates below the game crate keep their slots either way: the engine
//! arms them by name.
use std::collections::BTreeSet;
use std::sync::OnceLock;

fn plain(path: &str) -> String {
    let mut depth = 0usize;
    path.chars()
        .filter(|&c| match c {
            '<' => {
                depth += 1;
                false
            }
            '>' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0 && !c.is_whitespace(),
        })
        .collect()
}

fn listed(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| !line.is_empty())
        .map(plain)
        .collect()
}

fn list() -> Option<&'static BTreeSet<String>> {
    static LIST: OnceLock<Option<BTreeSet<String>>> = OnceLock::new();
    LIST.get_or_init(|| {
        let file = std::env::var_os("HORIZON_PE_SLOTS")?;
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("HORIZON_PE_SLOTS: {}: {e}", file.to_string_lossy()));
        Some(listed(&text))
    })
    .as_ref()
}

/// Whether the slots are limited to a list.
pub fn limited() -> bool {
    list().is_some()
}

/// Whether the function `target` may be a point and take a slot.
pub fn allowed(target: &str) -> bool {
    list().is_none_or(|only| only.contains(&plain(target)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_names_functions_as_a_mixin_does() {
        let only = listed(
            "# the hooks\nhorizon_client::game::native_compat::Game<'_>::native_key\n\n  a::b::f  # one more\n",
        );
        assert_eq!(only.len(), 2);
        assert!(only.contains(&plain("horizon_client::game::native_compat::Game::native_key")));
        assert!(only.contains(&plain("a :: b :: f")));
        assert!(!only.contains(&plain("a::b::g")));
        assert_eq!(plain("m::<T as Trait<'_>>::f"), "m::::f");
    }
}
