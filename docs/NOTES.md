# Notes

## What Kubbur is for

A small, fast macOS + zsh terminal for one person: command blocks, native tabs,
launch configs, history suggestions. Speed and light weight beat features. AI is
only the one-line Cmd+I lookup; nothing more of it.

## For every change

- `scripts/check.sh` passes; `scripts/check.sh bench` for anything touching drawing,
  parsing, startup or dependencies, with results not noticeably worse.
- No new dependencies. Removing one is worth it when what replaces it is small and clear.
- A bug fix comes with a test that failed before it. Release builds abort on a panic, which
  closes every tab, so nothing a program prints may cause one (`src/session/fuzz.rs`;
  set `KUBBUR_FUZZ_SEEDS` for a longer run).
- The Mac build can only be type-checked in the container. Keep Mac-only code small and
  list what to try below.

Measured on the Pi with software rendering, so only for comparison: window after about
90 to 120 ms, idle CPU 0, memory 106 MB at start and 137 MB after output, `cat` of 14 MB in
2.2 to 2.4 s, 59 crates in the Mac build. One run differs from the next by up to 5%, so run two
builds in turn, a few times, before believing a difference.

The Pi's kernel ignores `mem_limit` in `compose.yaml` (it has no memory control group). A Linux release
build from nothing can use up its memory and slow down all that runs there: use `CARGO_BUILD_JOBS=1`.

`KubburSymbols-Regular.ttf` is Symbols Nerd Font 3.5.1 cut down with fontTools to U+E0B4 to U+E0D7 and the
folder, U+E5FF, and renamed: 15 KB in place of 2.5 MB. `image` in `src/render.rs` has the list of
what `eza` prints for folders.

## Known limits

A click in a typed line that has tabs in it (from a paste) lands a few characters
off, and lines above a `for>` or `quote>` prompt cannot be reached. With the scrollback full and
output pouring in, search highlights can be a few lines off for up to 250 ms.

Lines that `cat` numbered and that went on in a second row keep the empty space from below the number when the
window gets wider or narrower, now somewhere in the line. Copying leaves it out.

## Tried and dropped

- Joining the 1 KB reads a Mac terminal gives into bigger ones: 2 to 3% slower (17 MB in 130 ms, not 126).
- Asking before a paste of several lines where there is no bracketed paste: in the way of `cat > file`.
- Dropping bytemuck's derive, memchr, base64, unicode-width:
  other crates pull them in anyway.
- Speed: remembering that no row carries a block tag, to skip searching the scrollback every
  frame (0.8 ms on the Pi): 25 subtle lines for a gain within noise. Also nothing to win from a
  frame cap (vsync does it), copying cells out of the lock, bigger reads or one drawing pass.
- Not built, on purpose: splits, input editor, collapse/bookmark, command palette, global
  hotkey, ligatures, images, blur, key config, regex search (cost or no need).
- Wrapping `exec` in a function to keep blocks after `exec zsh`: would break `exec 3>&1`.
- A light and a dark theme that follow the system: one theme is enough for now.

- `lto = "off"`: a release build after touching `main.rs` in 14.5 s, not 19.5 (on the Pi), and a binary 2.5%
  smaller, but output maybe 1% slower. Debug builds are the ones we wait for, and they take under a second.
- Stand-ins like the one for `regex-automata` for `polling` and `tracing`, which Kubbur hardly uses either: each
  builds in half a second, next to others.
- `winit` 0.31, for now: only a beta (0.31.0-beta.5), with other calls. It uses the same `objc2` as Kubbur, which
  would take the Mac build from 59 to 47 crates, with nothing built in two versions and no `syn`.

- `cat` numbered by `awk` in the shell: long lines went on below the numbers, and tabs needed them 8 wide.

## Try on the Mac

- An `ssh` connection that drops: the background and title bar change back.
- Word of the day: in the first tab at every start, in front after the tabs are restored, also with several windows, and a new one the
  next day in a Kubbur that was left open. No "Last login" in any tab.
- The font is JetBrains Mono without having it installed (it is inside the app); bold and italic
  too: `printf '\e[1mbold \e[0;3mitalic \e[1;3mboth\e[0m\n'`. Under `cargo run` it is Menlo unless installed.
- A click in the line you are typing moves the cursor; with a grey suggestion showing, a click
  on it must not accept it. Dragging still selects.
- `sleep 11` in one tab, switch to another app, with Do Not Disturb off: a notification should appear. macOS asks
  for permission the first time. An ad-hoc signed app might be refused; the title mark
  works either way.
- option_as_alt = "left" or "right" with an Icelandic layout: the other Option still composes @ | { } [ ] without ESC. Edit the config while running: open windows follow at once.
- Cmd+click a URL inside another URL (`?r=https://b.com`), on both parts; Cmd+click in `vim` with mouse on, no stray release.
- Move a window to a display with another scale: `stty size` fine and `printf '\e[14t'` (pixel size) follows.
- Copy and paste in a Mac build now use NSPasteboard instead of arboard: copy with Cmd+C (a block and a selection), paste with Cmd+V (including text with á, þ, emoji and a multi-line paste), and OSC 52 (`printf '\e]52;c;%s\a' "$(printf hi | base64)"` then Cmd+V elsewhere). Empty or non-text clipboard: Cmd+V does nothing at the prompt.
- Cmd+V in Claude Code with a picture on the clipboard adds the picture (it gets an empty paste, as from other terminals).
- OSC 52 only counts from the tab in use: `sleep 3; printf '\e]52;c;%s\a' "$(printf hidden | base64)"`, go to another tab before it ends, Cmd+V there: still what you copied before.
- The app is signed with the hardened runtime: it starts and draws, and `osascript -e 'tell application "Finder" to get name of home'` in a tab works or asks first. If it is refused, the app needs the apple-events entitlement.
- Cmd+Enter on a selected block (click or Cmd+Up) puts its command on the prompt, after what you typed; a multi-line command stays one paste and is not run. Nothing while a command runs or in `vim`.
- Shift+PageUp/PageDown scroll a screen, Cmd+Home/End go to the top and bottom, a selected block stays selected. In `vim` and `less` Shift+PageUp still reaches the program.
- Option+Right takes one word of the grey suggestion, also with `option_as_alt = "none"` (it sends ESC f); with no suggestion it moves a word. Try a path with your own WORDCHARS.
- Cmd+P lists `Host` names from ~/.ssh/config after the launch configs; choosing one opens a tab titled `ssh HOST` with blocks working. Add a host while Kubbur runs: it shows at the next Cmd+P.
- Cmd+Shift+T after the close button and `exit` (Cmd+W is confirmed): the tab comes back in the same window, same folder and fixed title. After Cmd+Q and a restart it does not (the list is not saved).
- Window menu (after winit's own): Minimize (Cmd+M), Zoom, Enter Full Screen (Ctrl+Cmd+F) work; AppKit adds the window list and its tab items once, none doubled. Ctrl+Tab and Cmd+Shift+[ ] still switch tabs; Cmd+` still cycles windows.
- Cmd+, opens ~/.config/kubbur/config.toml in the default text editor; with the file gone it is created from the defaults first, and an existing one is never touched.
- Option+forward-delete (fn+Option+Backspace) deletes the word after the cursor in zsh.
- Cmd+Shift+W with three tabs closes all; with a command running in any of them it asks once ("Close again"), then ends them. Cmd+Shift+T brings the tabs back one by one.

- `cat` of a source file, with and without `bat`: Cmd+C on the block and on a selection has no numbers, and tabs
  are tabs; double click on the first word of a line takes only that; Cmd+click on a link that goes on in the next row.
- `less` of a short file (it stays on the screen; the `less` of macOS 12 may be too old for that) and a long one,
  `man ls`, `grep`, `diff`: coloured, and your own aliases for them still work.
- Glyphs come from `src/fonts/coretext.rs`, no longer from crossfont: `HANDOFF.md` has the steps.
- The config file, launch files and saved tabs are read by `src/toml.rs`: your own still work, and a mistake in one says its line.

## Try on the Mac: Metal

There is no wgpu in the Mac build; `src/gpu/metal.rs` draws with Metal directly. Run a debug
build once (`cargo run`): objc2 then checks every message signature against the runtime and
panics on a wrong one. For the release profile: `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release`.

- Text sharpness and colours: glyph edges, bold, grey text, the cursor, selection and block
  highlights. To compare, build commit 4cce59b, the last one with wgpu.
- Emoji and other colour glyphs; box drawing and block elements (`printf '\u2580\u2584\u2588\u2591\u2592\u2593\n'`).
- Resizing by dragging an edge, fast and slow: no stretched text, no flicker, no black strips;
  also zooming (Cmd+- and Cmd+=) and full screen in and out.
- A second window (Cmd+N) and a dragged-out tab: both draw, each at its own size.
- Moving a window to a display with another scale (Retina and an external one): text is sharp
  on both straight away.
- A hidden window: Cmd+H, minimize, cover with another window, another Space. The terminal stays
  responsive (no one-second stalls), and draws again at once when shown.
- Long output (`seq 1 2000000`, `cat` of a big file): smooth, no stutter or missing frames.
- Memory and CPU in Activity Monitor at start, after long output, after opening and closing several
  windows, and idle (CPU 0).
