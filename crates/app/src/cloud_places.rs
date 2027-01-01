// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Which cloud folders This PC lists (#93): the ones File Explorer's navigation pane shows.
//!
//! Windows lists every Cloud Files sync root, and some providers register one per synced folder
//! (Nutstore: one per library), while the navigation pane shows only the folder each provider pins
//! there (`Desktop\NameSpace` with `System.IsPinnedToNameSpaceTree`). So:
//! - a sync root that is a pinned folder, or inside one, is shown through that pinned folder
//!   (once, under the sync root's own name when they're the same folder);
//! - a root shown through no pinned folder is left out, as in Explorer: a provider's other roots,
//!   and the roots of one that pinned nothing, as a provider whose "show it in This PC" is turned
//!   off may leave its sync root behind and only take its pin away (#1238).

use std::path::{Path, PathBuf};

use arke_core::path::{key, key_within};

/// A Cloud Files sync root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyncRoot {
    /// Provider part of the sync root id (`OneDrive` in `OneDrive!S-1-5-...!Personal`).
    pub(crate) provider: String,
    pub(crate) label: String,
    pub(crate) path: PathBuf,
    /// The icon its provider registered, as `file,index` or `@{…}`.
    pub(crate) icon: Option<String>,
}

/// The sync roots as they were read one by one, each path once. One that couldn't be read costs
/// the list only itself.
pub(crate) fn gather<E: std::fmt::Debug>(
    read: impl IntoIterator<Item = Result<SyncRoot, E>>,
) -> Vec<SyncRoot> {
    let mut out: Vec<SyncRoot> = Vec::new();
    for root in read {
        let root = match root {
            Ok(root) => root,
            Err(e) => {
                log::warn!("a sync root could not be read: {e:?}");
                continue;
            }
        };
        let at = key(&root.path);
        if !out.iter().any(|r| key(&r.path) == at) {
            out.push(root);
        }
    }
    out
}

/// A folder pinned to the navigation pane: its name there, its target and its icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pinned {
    pub(crate) label: String,
    pub(crate) path: PathBuf,
    /// As `file,index` or `@{…}`.
    pub(crate) icon: Option<String>,
}

/// The icon of the listed cloud folder `path`, as `read` gets it from what was registered: the
/// one it is pinned with, which the navigation pane shows, else that of a sync root there. The
/// `roots` are asked for only when the pin's can't be read.
pub(crate) fn icon<T>(
    path: &Path,
    pinned: &[Pinned],
    roots: impl FnOnce() -> Vec<SyncRoot>,
    read: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    let at = key(path);
    pinned
        .iter()
        .filter(|p| key(&p.path) == at)
        .find_map(|p| read(p.icon.as_deref()?))
        .or_else(|| {
            roots()
                .iter()
                .filter(|r| key_within(&key(&r.path), &at))
                .find_map(|r| read(r.icon.as_deref()?))
        })
}

/// What a sync root is called: its folder's own name (#801), so a folder named `工作專案` synced
/// by Synology Drive isn't shown as "Synology Drive" and OneDrive's "OneDrive - Contoso" stays.
/// The provider's display name stands in for a root whose folder name says nothing: none at all (a
/// drive root), or one without a letter, like Nutstore's `Nutstore\1` (#1228), which Explorer
/// shows as "坚果云".
pub(crate) fn root_label(display_name: &str, folder: String) -> String {
    if folder.is_empty() || (!folder.chars().any(char::is_alphabetic) && !display_name.is_empty()) {
        display_name.to_owned()
    } else {
        folder
    }
}

/// The cloud folders to list, as (label, path), in the order of the sync roots.
pub(crate) fn pick(roots: &[SyncRoot], pinned: &[Pinned]) -> Vec<(String, PathBuf)> {
    let pinned_keys: Vec<String> = pinned.iter().map(|p| key(&p.path)).collect();
    // The pinned folder each root is shown through, if any: the innermost, the first of equals.
    let through: Vec<Option<usize>> = roots
        .iter()
        .map(|r| {
            let k = key(&r.path);
            (0..pinned_keys.len())
                .filter(|&pin| key_within(&k, &pinned_keys[pin]))
                .min_by_key(|&pin| std::cmp::Reverse(pinned_keys[pin].len()))
        })
        .collect();
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut shown_pins: Vec<usize> = Vec::new();
    for (root, through) in roots.iter().zip(&through) {
        let Some(pin) = *through else { continue };
        if shown_pins.contains(&pin) {
            continue;
        }
        shown_pins.push(pin);
        let entry = if key(&root.path) == pinned_keys[pin] {
            (root.label.clone(), root.path.clone())
        } else {
            (pinned[pin].label.clone(), pinned[pin].path.clone())
        };
        out.push(entry);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(provider: &str, label: &str, path: &str) -> SyncRoot {
        SyncRoot {
            provider: provider.into(),
            label: label.into(),
            path: path.into(),
            icon: None,
        }
    }

    fn pin(label: &str, path: &str) -> Pinned {
        Pinned {
            label: label.into(),
            path: path.into(),
            icon: None,
        }
    }

    /// The pin's own icon goes first, as in the navigation pane; a sync root's stands in for one
    /// that is missing or can't be read, and another folder's never does.
    #[test]
    fn a_folder_has_the_icon_it_is_pinned_with() {
        let phone = Path::new("/me/Phone");
        let with = |icon: &str| Some(icon.to_owned());
        let mut pinned = [pin("Drive", "/me/Drive"), pin("Phone", "/me/Phone")];
        pinned[0].icon = with("drive.ico");
        pinned[1].icon = with("pin.ico");
        let mut roots = vec![
            root("D", "Drive", "/me/Drive"),
            root("P", "1", "/me/Phone/1"),
        ];
        roots[0].icon = with("drive.ico");
        roots[1].icon = with("root.ico");
        let read = |icon: &str| (icon != "gone.ico").then(|| icon.to_owned());

        let unasked = || panic!("the pin's icon is enough");
        assert_eq!(icon(phone, &pinned, unasked, read), with("pin.ico"));
        for none in [None, with("gone.ico")] {
            pinned[1].icon = none;
            let found = icon(phone, &pinned, || roots.clone(), read);
            assert_eq!(found, with("root.ico"));
        }
        roots[1].icon = None;
        assert_eq!(icon(phone, &pinned, || roots.clone(), read), None);
    }

    fn labels(list: &[(String, PathBuf)]) -> Vec<&str> {
        list.iter().map(|(l, _)| l.as_str()).collect()
    }

    /// One sync program whose registration can't be read leaves the others in the list.
    #[test]
    fn a_root_that_fails_to_read_is_skipped_alone() {
        let read: Vec<Result<SyncRoot, &str>> = vec![
            Ok(root("OneDrive", "OneDrive", "/a/OneDrive")),
            Err("access denied"),
            Ok(root("OneDrive", "OneDrive again", "/a/OneDrive")),
            Ok(root("Other", "Other", "/a/Other")),
        ];
        let kept: Vec<String> = gather(read).into_iter().map(|r| r.label).collect();
        assert_eq!(kept, ["OneDrive", "Other"]);
    }

    /// Windows may spell one folder two ways.
    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_root_spelled_otherwise_is_listed_once() {
        let read: Vec<Result<SyncRoot, &str>> = vec![
            Ok(root("OneDrive", "first", r"C:\Users\me\OneDrive")),
            Ok(root("OneDrive", "again", r"c:\users\me\onedrive\")),
        ];
        let kept: Vec<String> = gather(read).into_iter().map(|r| r.label).collect();
        assert_eq!(kept, ["first"]);
    }

    /// Of pinned folders in one another the innermost shows the root, in whatever order they are
    /// registered.
    #[test]
    fn a_root_is_shown_through_the_innermost_pinned_folder() {
        let roots = [root("P", "Docs", "/me/Cloud/Work/Docs")];
        let mut pinned = [pin("Cloud", "/me/Cloud"), pin("Work", "/me/Cloud/Work")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["Work"]);
        pinned.reverse();
        assert_eq!(labels(&pick(&roots, &pinned)), ["Work"]);
    }

    #[test]
    fn a_root_is_named_after_its_folder_not_the_provider() {
        assert_eq!(root_label("Synology Drive", "工作專案".into()), "工作專案");
        assert_eq!(
            root_label("OneDrive", "OneDrive - Contoso".into()),
            "OneDrive - Contoso"
        );
        assert_eq!(root_label("OneDrive", "OneDrive".into()), "OneDrive");
        assert_eq!(
            root_label("Synology Drive", String::new()),
            "Synology Drive"
        );
    }

    #[test]
    fn a_folder_name_without_letters_gives_way_to_the_provider() {
        assert_eq!(root_label("坚果云", "1".into()), "坚果云");
        assert_eq!(root_label("坚果云", "12_3".into()), "坚果云");
        assert_eq!(root_label("", "1".into()), "1");
        assert_eq!(root_label("坚果云", "Docs 1".into()), "Docs 1");
        let label = root_label("坚果云", "1".into());
        let roots = [root(
            "Nutstore-mirror-root",
            &label,
            r"C:\Users\me\Nutstore\1",
        )];
        let pinned = [pin("坚果云", r"C:\Users\me\Nutstore\1")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["坚果云"]);
    }

    #[test]
    fn a_synced_folder_keeps_its_own_name_when_listed() {
        let label = root_label("Synology Drive", "工作專案".into());
        let roots = [root("SynologyDrive", &label, r"C:\Users\me\工作專案")];
        let pinned = [pin("Synology Drive", r"C:\Users\me\工作專案")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["工作專案"]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn one_provider_one_root_is_unchanged() {
        let roots = [root("OneDrive", "OneDrive", r"C:\Users\me\OneDrive")];
        let pinned = [pin("OneDrive", r"c:\users\me\onedrive\")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["OneDrive"]);
        assert!(pick(&roots, &[]).is_empty(), "nothing pinned");
    }

    #[test]
    fn a_provider_with_a_root_per_library_shows_the_pinned_one() {
        let roots = [
            root("Nutstore", "Nutstore", r"C:\Users\me\Nutstore\Nutstore"),
            root("Nutstore", "Nutstore-media", r"D:\media"),
            root("Nutstore", "Nutstore-work", r"C:\Users\me\Nutstore\work"),
            root("OneDrive", "OneDrive", r"C:\Users\me\OneDrive"),
        ];
        let pinned = [
            pin("Nutstore", r"C:\Users\me\Nutstore\Nutstore"),
            pin("OneDrive", r"C:\Users\me\OneDrive"),
        ];
        assert_eq!(labels(&pick(&roots, &pinned)), ["Nutstore", "OneDrive"]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn roots_inside_a_pinned_folder_show_as_that_folder_once() {
        let roots = [
            root("Nutstore", "Nutstore", r"C:\Users\me\Nutstore\Nutstore"),
            root("Nutstore", "Nutstore-work", r"C:\Users\me\Nutstore\work"),
        ];
        let pinned = [pin("坚果云", r"C:\Users\me\Nutstore")];
        let picked = pick(&roots, &pinned);
        assert_eq!(labels(&picked), ["坚果云"]);
        assert_eq!(picked[0].1, PathBuf::from(r"C:\Users\me\Nutstore"));
    }

    /// #1238: a provider's sync root may stay when "show it in This PC" is off; only its pin goes.
    #[test]
    fn a_provider_that_pinned_nothing_is_left_out() {
        let roots = [
            root(
                "SomeProvider",
                "Cloud",
                r"C:\Users\me\CloudDrive\1226474438\Cloud",
            ),
            root("OneDrive", "OneDrive", r"C:\Users\me\OneDrive"),
        ];
        let pinned = [pin("OneDrive", r"C:\Users\me\OneDrive")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["OneDrive"]);
        let shown = [
            pin("OneDrive", r"C:\Users\me\OneDrive"),
            pin("Cloud", r"C:\Users\me\CloudDrive\1226474438\Cloud"),
        ];
        assert_eq!(labels(&pick(&roots, &shown)), ["Cloud", "OneDrive"]);
    }

    #[test]
    fn a_sibling_with_a_common_prefix_is_not_inside() {
        let roots = [
            root("P", "Docs", r"C:\Docs"),
            root("P", "Docs2", r"C:\Docs2"),
        ];
        let pinned = [pin("Docs", r"C:\Docs")];
        assert_eq!(labels(&pick(&roots, &pinned)), ["Docs"]);
        assert!(!key_within(r"c:\docs2", r"c:\docs"));
    }
}
