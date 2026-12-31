# Handoff

Where the work stands, for whoever picks it up next, on the Mac or on the Raspberry Pi.

- **Before anything else:** `git pull`, then read this file.
- **Before you stop:** bring it up to date and commit and push it with your work. Say what you did,
  what you left, and what you are unsure about. Replace what is old, so that it stays about a page.
- Work on the branch named here. Only the Mac, with the user there, merges into `main` and publishes.

## Now (2026-12-31)

`main` is 0.9.0, published. `fewer-crates`, `mac-action` and `cat-numbers` are merged into it and can be deleted.

| Who | Branch | What |
| --- | --- | --- |
| Mac | `zero-crates` | try it by hand, then merge it and publish 0.10.0 |
| Pi | | nothing under way |

## `zero-crates`: no crates at all

59 crates in the Mac build are now none, and the same on Linux. What took their place, one commit each:

| Was | Is |
| --- | --- |
| `alacritty_terminal`, `vte`, `unicode-width` | `src/term/` |
| `polling`, `rustix`, `libc` and the like | `src/pty.rs`, `src/sys.rs` |
| `objc2` and its frameworks, `block2` | `src/objc.rs`: `msg![object, c"doThis:", argument]` |
| `winit` | `src/window/` |
| `wgpu`, `arboard`, `crossfont`, only on Linux | `src/gpu/soft.rs`, `src/window/x11.rs`, `src/fonts/freetype.rs` |
| `base64`, `memchr`, `log`, `bitflags` | a few lines each |

- `msg!` cannot check what it is given: the types have to be those in Apple's documentation, and a number is
  written with its type. Structs over 16 bytes come back another way on Intel; `objc::send` sees to it.
- Checked against the old crates before they went: the width of every character, the terminal with random input
  side by side, 16,400 pictures of characters on Linux. Then 4000 more seeds of `src/session/fuzz.rs`.
  Side by side with random input, one seed (50961) once differed in a way that was not explained and did not come back.
- On the Pi: `cat` of 14 MB takes 1.4 s, not 2.4; memory at the start 10 MB, not 106 (most of that was
  the Vulkan driver, which the Mac never had); the binary 0.9 MB, not 5.1.
- New: text from the emoji window is typed. `winit` lost it.

**On GitHub's Mac** `scripts/try.sh` now drives the app at every push, with real keys and a real mouse: typing, dead
keys, copy and paste, selecting, resizing, tabs, dragging one out, merging, full screen, Cmd+Q and what comes back.
All of it works. If that step ever fails without a change to blame, run it again first: it is young.

Fixed on the way, wrong in 0.9.0 too: windows merged from the Window menu just before Cmd+Q came back as separate ones.

**Not tried: a person at a Mac.** The list is "Try on the Mac: no crates" in `docs/NOTES.md`. Typing with an Icelandic
layout, dragging tabs, the trackpad and a Retina screen matter most.

## Publishing

By hand as in `CLAUDE.md`, or push a tag such as `v0.9.0`, which has to be the version in `Cargo.toml`: GitHub then builds
`Kubbur.tar.gz` for both kinds of Mac into a **draft** release, in about three minutes.
What is new has to be written into the draft by hand. Then publish it.

## Open

- Notifications: macOS accepts and delivers them, seen in its log. The banner itself has not been seen, as Do Not
  Disturb was on. The call is now our own too.
- Five ssh tests skip themselves on the Mac, whose bash is too old. They run in the container.
- What else to try by hand on the Mac is in `docs/NOTES.md`.
