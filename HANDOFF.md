# Handoff

Where the work stands, for whoever picks it up next, on the Mac or on the Raspberry Pi.

- **Before anything else:** `git pull`, then read this file.
- **Before you stop:** bring it up to date and commit and push it with your work. Say what you did,
  what you left, and what you are unsure about. Replace what is old, so that it stays about a page.
- Work on the branch named here. Only the Mac, with the user there, merges into `main` and publishes.

## Now (2026-12-30)

`main` is 0.8.0, published. The Pi's task, fewer crates and faster builds, is done on `fewer-crates` and
waits for the Mac. Tests (three times), lint for both systems and the bench pass there for every change.

| Who | Branch | What |
| --- | --- | --- |
| Mac | `fewer-crates` | try it as below, then merge |
| Mac | `mac-action`, then `cat-numbers` | each starts from the one before; as below |
| Pi | | nothing under way |

## What is on `fewer-crates`

Four small fixes so that the checks run on Linux again (the bench waited for a window title that had
changed, for ever), then three changes. On the Pi, for the Mac build without its linking, best of three:

| After | Crates | Release, from nothing | CPU time | After touching `main.rs` | Debug, from nothing |
| --- | --- | --- | --- | --- | --- |
| 0.8.0 | 76 | 67 s | 113 s | 23 s | 43 s |
| own TOML reader, no `serde` | 67 | 57 s | 97 s | 20 s | 34 s |
| stand-in for `regex-automata` | 65 | 47 s | 77 s | 19 s | 29 s |
| CoreText without `crossfont` | 59 | 46 s | 75 s | 19 s | 28 s |

Window, memory, idle and output speed did not change.

- **`src/toml.rs`** agreed with the `toml` crate on its whole test suite but for dates, and on a million made-up files.
  It no longer takes a table written as a list, `font = ["Menlo", 13]`, which worked by accident.
- **`stubs/regex-automata`** has the names that `alacritty_terminal` needs to compile, and nothing that runs.
  A new `alacritty_terminal` may need more names; its `lib.rs` says what to do.
- **`src/fonts/coretext.rs`** has only run in the tests, on a Mac of GitHub's. It is about 230 lines, much of it unsafe,
  and gains 6 crates but hardly any time. If it gives trouble, revert that one commit; the others do not need it.

## Try on the Mac before merging

1. `cargo test`. `characters_come_out_as_their_font_has_them` and `folders_are_drawn_and_no_other_icons` are
   the first to run the CoreText code. The build must link, too: the Pi cannot do that.
2. `scripts/bundle.sh` and `scripts/look.sh` on the commit before "Kubbur asks CoreText for its glyphs itself", keep
   `dist/look-*.png` elsewhere, then the same on that commit. The text should be the same to the pixel.
3. Fonts in the config: Menlo, one of your own, one that does not exist (gives Menlo). Bold and italic in each.
   Characters from other fonts: `echo '日本 🦀 ⌘ ✔ ☃ ➜'`.
4. Your own config, launch files and the tabs saved by 0.8.0 still open. A mistake in the config says its line.
5. Zoom, and a display with another scale: text stays sharp.
6. Time `cargo build --release` from nothing and after touching `main.rs`: 17 and 8 s before.

## What is on `mac-action`

`.github/workflows/mac.yml` runs clippy, the tests and a release build on a Mac of GitHub's at every push. A tag such as
`v0.9.0` also builds `Kubbur.tar.gz` for both kinds of Mac into a **draft** release, to try and then publish by hand.
The tag has to be the version in `Cargo.toml`. That part has never run. No dmg: the app is not signed by Apple, so
macOS would block one that came through a browser. The Pi reads failures from the public API, without logging in.

Its first run was also the first of `src/fonts/coretext.rs`: that links, and its tests pass but for one that expected
the full stop as Linux rounds it. How text looks (steps 2 to 5 above) still needs your Mac.

## What is on `cat-numbers`

- `cat FILE` typed at the prompt has line numbers. The shell (`_kubbur_cat`) marks where the file begins and how many
  lines it has, and `src/numbers.rs` puts them in as private characters that are drawn as pale digits and not copied.
- `cat` and `less` have colours if `bat` is installed; `grep`, `diff` and `man` always.

Tried on the Pi with the real programs, Linux's, not the Mac's. Raise the version when it is merged.

## Next, if wanted

- `winit` 0.31, when it is no longer a beta: 59 to 47 crates, and nothing is built in two versions any more. It
  and the crates it brings are 25 of the 59 now, and the largest part of the build after Kubbur itself.

## Open

- Notifications: macOS accepts and delivers them, seen in its log. The banner itself has not been seen, as Do Not
  Disturb was on.
- Five ssh tests skip themselves on the Mac, whose bash is too old. They run in the container.
- What else to try by hand on the Mac is in `docs/NOTES.md`.
