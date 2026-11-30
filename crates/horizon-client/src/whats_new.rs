//! Horizon PE: what a release brought, said once on the title screen of the first start with it
//! (game/pocket/whats_new.rs), whether the app was updated or installed new.
//!
//! Only what a player notices or asked for: the features, and the faults reported in this
//! port's issues. Each line is one short sentence, so the card is read in a moment.
//!
//! A release that follows others closely carries their notes under its own ([`Earlier`], the
//! newest first): the card scrolls, and whoever skipped a release reads what it brought too.

/// A release's notes.
#[derive(Debug, PartialEq, Eq)]
pub struct Notes {
    pub version: &'static str,
    /// How the touch controls are played now, said first: what a player must know to enjoy
    /// them. None where a release changed nothing about them.
    pub controls: &'static [&'static str],
    pub new: &'static [&'static str],
    pub fixed: &'static [&'static str],
    /// The releases before, when they are so recent that many never saw their notes: shown
    /// under these, the newest first, below what the card shows at first.
    pub earlier: &'static [Earlier],
}

/// An earlier release's notes as a later one's card carries them: its lines word for word,
/// without the ones said above them on the same card.
#[derive(Debug, PartialEq, Eq)]
pub struct Earlier {
    /// The part's title on the card.
    pub heading: &'static str,
    /// The version whose notes these are.
    pub version: &'static str,
    /// Its own Controls part, all of it.
    pub controls: &'static [&'static str],
    pub new: &'static [&'static str],
    pub fixed: &'static [&'static str],
}

const CONTROLS_1_1_1: &[&str] = &[
    "Hold Attack to keep hitting. No tapping: it hits each time your weapon is ready.",
    "Hold Use to keep placing. Blocks go the same way, so a bridge stays straight.",
    "Hitbox size: raise it and a near miss still hits. Options > Controls > Touch.",
];
const NEW_1_1_1: &[&str] = &["Your own music keeps playing while you play."];
const FIXED_1_1_1: &[&str] = &[
    "Leaves and plants wave again with a shader pack.",
    "The mods button on the title screen follows a build to its end.",
    "The Catalog no longer offers mods an iPhone can't run.",
];

/// 1.1.1's notes under a later release's: all of them, its Controls part too.
const EARLIER_1_1_1: Earlier = Earlier {
    heading: "In 1.1.1, the release before",
    version: "1.1.1",
    controls: CONTROLS_1_1_1,
    new: NEW_1_1_1,
    fixed: FIXED_1_1_1,
};

/// 1.1.0's notes under a later release's: its own lines, but for its two about holding Attack
/// and Use, which 1.1.1's Controls part, above them on every card that carries these, says.
const EARLIER_1_1_0: Earlier = Earlier {
    heading: "In 1.1.0",
    version: "1.1.0",
    controls: &[],
    new: &[
        "The game engine is over 31,000 changes newer (Starling 0.8 to 0.9).",
        "A bigger hotbar you can slide along. Its size is in the Control Hub.",
        "A Catalog button on the title screen: mods, shaders and resource packs.",
        "Mods from the catalog are built into the app from Options > Mods.",
    ],
    fixed: &[
        "A mouse now works on iPhone and iPad.",
        "HDR can be turned on in the video settings.",
        "The catalog lists far more mods.",
        "The game no longer crashes at a grindstone.",
    ],
};

const NOTES: &[Notes] = &[
    Notes {
        version: "1.1.2",
        // Nothing changed about the controls: 1.1.1's part below says how they are played.
        controls: &[],
        new: &[
            "A build with your mods now takes about 5 minutes, not 30 to 60.",
            "While you wait, the Mods page says how many builds are ahead of yours.",
            "A build you no longer want can be stopped from the Mods page.",
            "The Catalog says Installed for a mod already built into your app.",
            "Virtual mouse: two fingers scroll, and a tap off the chat hides the keyboard.",
        ],
        fixed: &[
            "You can type in the forms a server shows you, such as a login.",
            "Hold Attack keeps hitting other players, as it does monsters.",
            "Mods keep their settings when you close the game.",
            "The Mods page follows a build as it goes, and a dismissed build comes back.",
        ],
        // 1.1.1 and 1.1.0 came out days before: their news is said again, the newer first,
        // for whoever skipped them.
        earlier: &[EARLIER_1_1_1, EARLIER_1_1_0],
    },
    Notes {
        version: "1.1.1",
        // 1.1.0 came out the day before: its controls and its news are said again here, for
        // whoever went from 1.0.0 straight to this one.
        controls: CONTROLS_1_1_1,
        new: NEW_1_1_1,
        fixed: FIXED_1_1_1,
        earlier: &[EARLIER_1_1_0],
    },
    NOTES_1_1_0,
];

const NOTES_1_1_0: Notes = Notes {
    version: "1.1.0",
    controls: &[],
    new: &[
        "The game engine is over 31,000 changes newer (Starling 0.8 to 0.9).",
        "Hold Attack on a monster: no tapping, it hits each time your weapon is ready.",
        "Hold Use with blocks: they all go the same way, so a bridge stays straight.",
        "A bigger hotbar you can slide along. Its size is in the Control Hub.",
        "A Catalog button on the title screen: mods, shaders and resource packs.",
        "Mods from the catalog are built into the app from Options > Mods.",
    ],
    fixed: &[
        "A mouse now works on iPhone and iPad.",
        "HDR can be turned on in the video settings.",
        "The catalog lists far more mods.",
        "The game no longer crashes at a grindstone.",
    ],
    earlier: &[],
};

/// The notes of `version`, if it has any.
pub fn notes(version: &str) -> Option<&'static Notes> {
    NOTES.iter().find(|notes| notes.version == version)
}

/// The notes to show an app of `version`: its own, unless they were seen. `seen`: the version
/// whose notes the player last closed, as the app wrote it down.
pub fn due(version: &str, seen: Option<&str>) -> Option<&'static Notes> {
    notes(version).filter(|notes| seen.map(str::trim) != Some(notes.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notes_show_once_for_an_update_and_for_a_new_install() {
        let notes = due("1.1.0", None).expect("a new install");
        assert_eq!(notes.version, "1.1.0");
        assert!(due("1.1.0", Some("1.0.0")).is_some(), "an update");
        assert!(due("1.1.0", Some("1.1.0\n")).is_none(), "seen");
        assert!(due("1.0.0", None).is_none(), "a version without notes");
        assert!(due("", None).is_none());
        // Each release has its own: an app of 1.1.0 that updates reads 1.1.1's.
        assert_eq!(
            due("1.1.1", Some("1.1.0")).map(|n| n.version),
            Some("1.1.1")
        );
        assert_eq!(
            due("1.1.2", Some("1.1.1")).map(|n| n.version),
            Some("1.1.2")
        );
    }

    /// The time a build takes is said as the Mods page says it (`mod_builds::USUAL_MINUTES`).
    #[test]
    fn the_notes_give_the_build_time_the_mods_page_gives() {
        let notes = notes("1.1.2").expect("1.1.2's notes");
        let said = format!("about {} minutes", crate::mod_builds::USUAL_MINUTES);
        assert!(notes.new.iter().any(|line| line.contains(&said)), "{said}");
    }

    /// 1.1.2's card has its own notes, then 1.1.1's, then 1.1.0's.
    #[test]
    fn the_newest_card_carries_the_two_releases_before_it_in_order() {
        let notes = notes("1.1.2").expect("1.1.2's notes");
        let carried: Vec<_> = notes.earlier.iter().map(|e| e.version).collect();
        assert_eq!(carried, ["1.1.1", "1.1.0"]);
    }

    /// What a card carries of an earlier release is that release's own lines, word for word,
    /// each of them or said above it on the same card: nothing of it is lost or reworded.
    #[test]
    fn an_earlier_releases_notes_are_its_own_words() {
        let mut carried = 0;
        for notes in NOTES {
            // A Controls part above an earlier release's: the card's own, then each part's.
            let mut controls_above = !notes.controls.is_empty();
            for earlier in notes.earlier {
                carried += 1;
                assert!(earlier.heading.contains(earlier.version));
                let theirs = super::notes(earlier.version).expect("the earlier release's notes");
                // Its Controls part whole, unless the card's own is the same one.
                if notes.controls != theirs.controls {
                    assert_eq!(earlier.controls, theirs.controls);
                }
                for (ours, own) in [(earlier.new, theirs.new), (earlier.fixed, theirs.fixed)] {
                    assert!(!ours.is_empty());
                    for line in ours {
                        assert!(own.contains(line), "{line}");
                    }
                    // The lines left out are the ones a Controls part above them says.
                    let left: Vec<_> = own.iter().filter(|l| !ours.contains(*l)).collect();
                    assert!(left.iter().all(|l| l.starts_with("Hold ")), "{left:?}");
                    assert!(left.is_empty() || controls_above, "{left:?}");
                }
                controls_above |= !earlier.controls.is_empty();
            }
        }
        assert_eq!(carried, 3, "1.1.1 carries one release, 1.1.2 two");
    }

    #[test]
    fn the_notes_are_short() {
        for notes in NOTES {
            assert!(!notes.new.is_empty() && !notes.fixed.is_empty());
            // What the card shows before it is scrolled: a heading costs a line and a half, and
            // the card is no taller with three of them.
            let headings = if notes.controls.is_empty() { 2 } else { 3 };
            let lines = notes.controls.len() + notes.new.len() + notes.fixed.len();
            assert!(lines + 2 * headings <= 14, "a card, not a page");
            let earlier = notes.earlier.iter();
            let earlier = earlier.flat_map(|e| e.controls.iter().chain(e.new).chain(e.fixed));
            let own = notes.controls.iter().chain(notes.new).chain(notes.fixed);
            for line in own.chain(earlier) {
                assert!(line.chars().count() <= 80, "{line}");
                assert!(line.ends_with('.'), "{line}");
            }
        }
    }
}
