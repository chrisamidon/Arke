# Local changes to Arke

Changes made to a clone of [Koimsurai/Arke](https://github.com/Koimsurai/Arke), on top of commit
`df73254`. To see the full diff, run `git diff df73254`.

## Summary

| # | Change | Effect |
| --- | --- | --- |
| 1 | Cloud folders use the icon Windows has for them | A phone linked with Phone Link, OneDrive and others look as they do in File Explorer, not like a generic cloud |
| 2 | Registry values are looked up per user, then per machine, one by one | A cloud folder registered partly in each place is no longer dropped |
| 3 | Duplicate sync folders are found whatever their spelling | `C:\Users\Me\OneDrive` and `c:\users\me\onedrive\` count as one folder |
| 4 | The innermost pinned folder wins | With nested pinned folders, a synced folder gets the right name and icon |
| 5 | WSL distros use their own logo | Ubuntu shows the Ubuntu logo, not a terminal |
| 6 | PDF pages are rendered at the size asked for | Previews should need about half the memory on a 150% display |

Changes 1 and 5 are the visible ones. Changes 2 to 4 fix edge cases found while reviewing the same
code; none of them caused the wrong icon. Change 6 is a separate problem that a failing test showed.

## 1. Real icons for cloud folders

**Problem.** Windows registers a phone linked with Phone Link as a cloud sync folder (provider
`CrossDevice`). Arke drew the same cloud glyph for every such folder and never read the icon the
provider registered.

**Now.** For each cloud folder, Arke uses the first of these it can read:

1. `DefaultIcon` of the folder's entry in File Explorer's navigation pane
2. `IconResource` of the Windows sync root
3. Arke's own cloud glyph

**Behavior to know about**

- The real icon shows with Arke's own icon theme too, not only with "Windows' icons". Arke already
  treats drives that were given a custom icon this way.
- It applies wherever Arke draws the folder as a place: the sidebar, the collapsed sidebar, Home
  and so on. Tabs and the path bar are unchanged.
- These entries are still cloud folders internally (`PlaceKind::Cloud`), so sync status and menus
  work as before.
- Icons are read on a background thread, and again each time the list of places reloads.
- Icon files on a network location are not read, so an unreachable server can't hold things up.

## 2. Registry values split between user and machine

**Where.** `pinned_cloud_folders()` in `crates/app/src/platform/windows.rs`

**Problem.** If a folder's class existed under `HKEY_CURRENT_USER`, Arke read everything from there
and ignored `HKEY_LOCAL_MACHINE`. A user key holding just one override made the folder disappear.

**Now.** The pinned flag, target folder, name and icon are each looked up in `HKEY_CURRENT_USER`
first, then `HKEY_LOCAL_MACHINE`. Empty text values count as missing. A user who unpinned a folder
still has it hidden. `reg_key_exists()` had no other use and was removed.

## 3. Duplicate sync folders

**Where.** `gather()` in `crates/app/src/cloud_places.rs`

**Problem.** Paths were compared exactly, so a different case or a trailing backslash made one
folder count as two.

**Now.** Paths are compared in Arke's normalized form (`arke_core::path::key`), as `pick()` already
did.

## 4. Nested pinned folders

**Where.** `pick()` in `crates/app/src/cloud_places.rs`

**Problem.** A synced folder was matched to the first pinned folder containing it, in registry
order. With both `Cloud` and `Cloud\Work` pinned, `Cloud\Work\Docs` could appear under `Cloud`.

**Now.** The innermost pinned folder is used, whatever the order.

## 5. WSL distro logos

**Where.** `wsl_icon()` in `crates/app/src/platform/windows.rs`, drawn by `place_visual()` in
`crates/app/src/assets.rs` through the new `SystemIcon::Wsl(root)`.

**Problem.** Every distro had the same terminal icon.

**Now.** Arke finds the distro by name under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss\{id}` and shows `shortcut.ico` from its
`BasePath` folder. Distros without that file keep the terminal icon. As with cloud folders, the
logo shows with either icon theme and is read again when the list of places reloads. WSL is not
started. The logo also shows where Arke draws the distro's root with this icon, such as the path
bar.

`wsl_distro_of()` takes the distro's name from its path, and the registry path is now a shared
constant, `LXSS`, also used by `wsl_distros()`.

## 6. Oversized PDF pages

**Where.** `render()` in `crates/platform/src/windows/pdf.rs`

**Problem.** On a PC set to 150% display scaling, Windows returned PDF pages 1.4 times larger than
Arke asked for. Arke used them as they came, which takes about twice the memory (1.4 x 1.4, worked
out from the size, not measured). The likely cause is
Windows applying the display's scale itself, but this was not confirmed at other scale settings.

**Now.** Arke compares the page it gets with what it asked for. If Windows enlarged it, Arke renders
it once more with a smaller request and remembers the factor, so later pages are right the first
time. If the factor changes, it is measured again. Sizes can be off by a pixel from rounding.

The factor is kept in `ENLARGED`; `ask_for()` works out the request, `other_scale()` notices a wrong
factor, and `render_at()` does the rendering that was part of `render()`.

This problem is also in the original code: `renders_pages_with_windows` fails there on this PC.

## Files changed

| File | Changes | What is in it |
| --- | --- | --- |
| `crates/app/src/assets.rs` | 1, 5 | `place_visual()` asks for the real icon of cloud folders and distros |
| `crates/app/src/shell.rs` | 1, 5 | New `SystemIcon::Cloud(path)` and `SystemIcon::Wsl(root)` |
| `crates/app/src/cloud_places.rs` | 1, 3, 4 | `SyncRoot` and `Pinned` keep their icon; new `icon()` picks which to use; `gather()` and `pick()` fixed |
| `crates/app/src/platform/windows.rs` | 1, 2, 5 | Reads `DefaultIcon` and `IconResource`; new `cloud_icon()`, `wsl_icon()` and `wsl_distro_of()`; `reg_key_exists()` removed |
| `crates/app/src/system_look.rs` | 1, 5 | New `reread_places()` |
| `crates/app/src/explorer/events.rs` | 1, 5 | Calls `reread_places()` when places reload |
| `crates/app/src/platform/linux/icons.rs` | 1, 5 | No such icons on Linux; Arke's own stay |
| `crates/platform/src/windows/icons.rs` | 1, 5 | New `registered_icon()`, sharing its loading code (`referenced()`) with `default_app_icon()` |
| `crates/platform/src/windows/pdf.rs` | 6 | Measures and corrects the page size |
| `crates/app/src/tests/system_look.rs` | 1, 5 | New test |

## Tests

New tests:

| Test | Covers |
| --- | --- |
| `a_folder_has_the_icon_it_is_pinned_with` | Change 1: which icon is used |
| `cloud_folders_and_distros_have_their_own_icons` | Changes 1 and 5: drawn with Arke's own theme, and read again |
| `listed_cloud_folders_have_their_icons` | Change 1: the real cloud folders on this PC (run by hand) |
| `a_root_spelled_otherwise_is_listed_once` | Change 3 |
| `a_root_is_shown_through_the_innermost_pinned_folder` | Change 4 |
| `a_distro_is_told_by_its_root` | Change 5: finding the distro's name |
| `a_renderer_that_enlarges_is_asked_for_less` | Change 6: measuring the factor, and when it changes |
| `installed_distros_have_their_logos` | Change 5: the real distros on this PC (run by hand) |

Change 2 has no test of its own: it reads the real registry, which Arke's tests must not depend on.

**Results** (Windows 11, all six changes, each test in its own process):

- Full workspace (`cargo nextest run --workspace --no-fail-fast`): 5693 tests ran, 5692 passed and 1
  failed; 95 are marked to be run by hand.
- The failure, `overlay_host::tests::a_program_answers_for_each_item`, is in code these changes don't
  touch. It got no answer from its helper process during the full run, and passed 5 times out of 5
  when run alone. The likely cause is the load of the full run; this was not confirmed.
- In earlier full runs of the app suite, two `thumb_host` tests failed and then passed alone.
  They passed in this run.
- Real folders on this PC: the phone, OneDrive and Ubuntu-26.04 icons all load.
- Clippy (app and platform) and formatting: clean.
- In the running app: the optimized build (`release-fast`) compiles, and the icons and PDF previews look correct.
- Not checked: the Linux build.

Arke's tests must each run in their own process, so use `cargo nextest run --workspace`. Plain
`cargo test` gives false failures.

## Build and run

```powershell
cargo arke                                       # debug build, can run beside the installed Arke
cargo build --profile release-fast --bin arke    # optimized: target\release-fast\arke.exe
```

Quit the installed Arke before starting the optimized build, or the installed one may open the
window instead.

## Sending this upstream

Arke closes pull requests automatically for now (see `CONTRIBUTING.md`). It asks for an issue that
says where in the code the cause is; the sections above have that.

![example](/.github/assets/Screenshot-2027-01-01.png)

