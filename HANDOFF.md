# Handoff

Where the work stands, for whoever picks it up next, on the Mac or on the Raspberry Pi.

- **Before anything else:** `git pull`, then read this file.
- **Before you stop:** bring it up to date and commit and push it with your work. Say what you did,
  what you left, and what you are unsure about. Replace what is old, so that it stays about a page.
- Work on the branch named here. Only the Mac, with the user there, merges into `main` and publishes.

## Now (2026-12-31)

`main` is 0.9.0, published. `fewer-crates`, `mac-action` and `cat-numbers` are
merged into it and can be deleted. Nobody has anything under way.

| Who | Branch | What |
| --- | --- | --- |
| Mac | | nothing under way |
| Pi | | nothing under way |

## What is new in 0.9.0

- **Line numbers for `cat`**, and colours for `cat`, `less`, `grep`, `diff` and `man`: `src/numbers.rs`, `shell/kubbur.zsh`.
  An alias of your own turns Kubbur's off. That is why `cat` had no numbers on the Mac at first: `~/.aliases` made it `bat`.
- **59 crates, not 76.** `src/toml.rs` reads the config, `stubs/regex-automata` stands in for a crate that nothing uses (a new
  `alacritty_terminal` may need more names; its `lib.rs` says what to do), and `src/fonts/coretext.rs` draws the glyphs.
  On the Mac a release build takes 14 s from nothing, not 19, and 8 s after touching `main.rs`, not 9.
- **GitHub tests every push on a Mac**: `.github/workflows/mac.yml`. A run that fails without any step never got a Mac.

Tried on the Mac: `look.sh` gives the same pictures to the pixel with crossfont and with CoreText, in every theme, on a
screen of normal resolution. Menlo, a font that does not exist, zoom, `cat`, the colours, a mistake in the config and
tabs after a restart are fine too. Not confirmed: that text is sharp on a Retina screen. If CoreText gives trouble,
revert 899870c alone; the rest does not need it.

## Publishing

By hand as in `CLAUDE.md`, or push a tag such as `v0.9.0`, which has to be the version in `Cargo.toml`: GitHub then builds
`Kubbur.tar.gz` for both kinds of Mac into a **draft** release, in about three minutes. 0.9.0 was the first made that way.
What is new has to be written into the draft by hand. Then publish it.

## Next, if wanted

- `winit` 0.31, when it is no longer a beta: 59 to 47 crates, and nothing is built in two versions any more. It
  and the crates it brings are 25 of the 59 now, and the largest part of the build after Kubbur itself.

## Open

- Notifications: macOS accepts and delivers them, seen in its log. The banner itself has not been seen, as Do Not
  Disturb was on.
- Five ssh tests skip themselves on the Mac, whose bash is too old. They run in the container.
- What else to try by hand on the Mac is in `docs/NOTES.md`.
