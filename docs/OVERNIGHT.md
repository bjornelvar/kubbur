# Overnight run

Working notes for an unattended run that started 2026-12-27. The orchestrator
rereads this before every task; it is the memory of the run. Delete it when done.

## What Kubbur is for

A small, fast macOS + zsh terminal for one person: command blocks, native tabs,
launch configs, history suggestions. Speed and light weight beat features. AI is
only the one-line Cmd+I lookup; nothing more of it, ever.

## Rules for every change

- Work on the `overnight` branch, one task at a time. Exception: the Metal
  renderer goes on `metal`.
- One commit per change, so any of them can be dropped. The orchestrator commits
  and pushes to `origin`; agents leave their work uncommitted in the tree.
- `scripts/check.sh` must pass; `scripts/check.sh bench` for anything touching
  drawing, parsing, startup or dependencies. Results must not get noticeably worse.
- No new dependencies. Removing one is worth it when what replaces it is small,
  clear and loses nothing.
- Everything runs in the container (`docker compose run --rm -T dev ... </dev/null`),
  never on the host. One build at a time: the Pi has 4 GB and runs other services.
  Do not touch other containers or projects.
- A bug fix comes with a test that failed before it. A feature comes with tests, and
  with screenshots looked at (`scripts/shot.sh`) if it is visible.
- The Mac build can only be type-checked here. Keep Mac-only code small and in
  `src/mac.rs`, check it against the crate sources, and list it under "Try on the Mac".
- Code style: as the files around it. Short, plain comments about why. Update
  README.md, examples/config.toml and the tests that tie them together.
- Do not add filler. If nothing worthwhile is left, stop.

## When to stop

Whichever comes first: weekly usage at 60%, 08:00 on 2026-12-28 (America/Chicago), or
nothing worthwhile left. Check with `cd /tmp && claude -p "/usage"` before each task.
If the 5-hour session is above 90%, wait for its reset instead. On stopping: delete
the hourly check-in, write the summary, leave the tree clean and pushed.

## Baseline (3177b80, Linux build on the Pi, software rendering)

124 crates in the Mac build. Binary 5,512,024 bytes (padded to 64 KB steps). Window
in about 0.5 s (measured in 0.5 s steps). Idle CPU 0. Memory 107 MB at start, 136 MB
after output. `cat` of 14 MB: 2.4 to 2.5 s, 390 to 440 CPU ticks.

## Queue

1. **Search, Cmd+F.** Bar at the bottom like the ask bar, results as you type,
   matches highlighted, "3 of 17". Enter and Cmd+G go to the next match upwards,
   Shift reverses, Esc closes. If a block is selected when it opens, search only that
   block. Plain text; ignore case unless the query has capitals. Matches may span
   wrapped lines. Scan the scrollback when the query or the output changes, never per frame.
2. **Long-command notification.** When a command that ran at least `notify_after`
   seconds (default 10, 0 is off) ends and its tab is not the focused one: mark the tab
   title, and on the Mac post a notification through UserNotifications using objc2
   directly, without a new crate. It must not crash outside an app bundle (cargo run).
3. **Restore tabs.** Remember windows, their tabs in order, folders and fixed titles;
   reopen them on a plain start. Not with DIR or --launch. Saved on change, written
   atomically, so it survives a crash. Closing the last tab yourself means nothing to
   restore; quitting restores. `restore = true` in the config. No scrollback, no commands.
4. Fewer dependencies: done, see below. What is left is wgpu, item 5.
5. Metal renderer: written, on branch `metal` (115 to 77 crates), never run. Merge it only
   after it has been tried on the Mac; how is described in docs/OVERNIGHT.md on that branch.
6. Speed: profiled, see below.
7. Features: done, see below. Maybe later: Option+click moves the cursor on the prompt line;
   a light/dark theme pair.

8. Reliability: done, see below.
9. To decide, not built: clicking in the prompt line moves the cursor (about 70 lines,
   needs a zsh widget, since plain arrow keys would accept a suggestion); follow light/dark.

## Done

- 3177b80 blocks inside ssh (before the run)
- Search, Cmd+F. Known limit: with scrollback full and output pouring in, highlights can
  be a few lines off until the next rescan (at most 250 ms).
- Long-command notification: `*`/`!` in the tab title plus a macOS notification. The end
  of an ssh session itself is not announced. block2 became a direct dependency; it was
  already in the tree.
- Restore tabs (`session.toml`, a launch config). Dropped a disk flush on every `cd`.
- Shell/ssh review fixes: `exec zsh` and `omz reload` keep the blocks; setup works under
  ksh_arrays, err_exit and a remote `set -u`; no temp folder left behind; long commands are
  not cut inside an escape; suggestions no longer scan the history on every key; the ssh
  command is 7.9 KB, under Dropbear's 9000. Tested that no shell option of yours changes.
- Window/input review fixes: Option as Alt per side, URLs inside URLs, stray mouse release
  after Cmd+click, pixel size after a display change, OSC 11 fills the whole window, Cmd+Q
  could save a half-closed session.
- Fewer dependencies: 124 to 115 crates. Trimmed objc2 features; pollster, env_logger and (on
  the Mac) arboard replaced by a few lines each. RUST_LOG no longer does anything.
- Output path fixes: an endless synchronized update no longer freezes the view; marks stay
  in order with text; programs cannot forge block tags; Esc stops a running question; its
  output is capped and colour codes removed; the glyph atlas grows only when one screen does
  not fit; replies and commands kept are bounded; missing combining marks draw no box.
- Profiled output. Of 2.45 s for 14 MB, parsing is 0.4 s and the kernel and `cat` 0.9 s; the rest
  is software rendering, which a Mac does not have. The window size was asked for under the
  state lock (most of the lock time); no longer.
- Features: Cmd+Enter reuses a block's command; Shift+PageUp/PageDown and Cmd+Home/End scroll;
  Option+Right takes a word of the suggestion; ssh hosts in Cmd+P; Cmd+Shift+T reopens a tab;
  a Window menu, Cmd+, for the config, Option+Delete, Cmd+Shift+W for the whole window.
- Branch `metal`: Metal without wgpu, 115 to 77 crates in the Mac build.
- Start-up: Kubbur's part of zsh's start went from 8.5 to 3.7 ms (a `grep` per key binding), and
  the first shell starts while the GPU and fonts load (60 ms sooner here with a slow .zshrc).
  bench.sh now measures the window in 20 ms steps: about 85 ms warm.
- Final review fixes: a start with DIR or --launch, or a shell that dies at once, no longer
  touches the saved tabs; notifications show program and subcommand only; other shortcuts
  take back "close again".
- Reliability: five crashes fixed, each of which would have closed every tab (four from
  alacritty_terminal: half a wide character in column 0, delete line while scrolled back, a
  selection in cleared scrollback, copying the oldest line; one a huge window size in the config).
  Random input runs as a one-second test, src/session/fuzz.rs; KUBBUR_FUZZ_SEEDS for longer.
  500 tabs opened and closed, 25,000 blocks, search open under a flood: nothing grows.
  Real ssh with bash, zsh, fish and tcsh: no defects.
- Random keys, clicks and resizes on the real window, 110 minutes and 9,500 actions: a window
  larger than the GPU can draw (font size 100) closed every tab, and an unusable surface was
  retried in a busy loop; zsh 5.9 itself aborts in a 2 by 2 terminal, so the shell is never
  told less than 4 by 3; two small arithmetic slips in the wheel and search highlight.

## Tried and dropped

- Dropping alacritty_terminal's serde feature, bytemuck's derive, memchr, base64, unicode-width:
  other crates pull them in anyway.
- Speed: remembering that no row carries a block tag, to skip searching the scrollback every
  frame (0.8 ms on the Pi): 25 subtle lines for a gain within noise. Also nothing to win from a
  frame cap (vsync does it), copying cells out of the lock, bigger reads or one drawing pass.
- Not built, on purpose: splits, input editor, collapse/bookmark, command palette, global
  hotkey, ligatures, images, blur, key config, regex search (cost or no need).
- Wrapping `exec` in a function to keep blocks after `exec zsh`: would break `exec 3>&1`.

## Try on the Mac

- Cmd+F: á, þ and ö typed into the search bar.
- `sleep 11` in one tab, switch to another app: a notification should appear. macOS asks
  for permission the first time. An ad-hoc signed app might be refused; the title mark
  works either way.
- Quit with Cmd+Q and start again: same windows, tabs in the same order, same folders.
  Also after dragging a tab to another window.
- option_as_alt = "left" or "right" with an Icelandic layout: the other Option still composes @ | { } [ ] without ESC. Edit the config while running: open windows follow at once.
- Cmd+click a URL inside another URL (`?r=https://b.com`), on both parts; Cmd+click in `vim` with mouse on, no stray release.
- Move a window to a display with another scale: `stty size` fine and `printf '\e[14t'` (pixel size) follows.
- Cmd+Q with several tabs and windows: the saved session keeps all of them (saving stops at the first window the system closes).
- Copy and paste in a Mac build now use NSPasteboard instead of arboard: copy with Cmd+C (a block and a selection), paste with Cmd+V (including text with á, þ, emoji and a multi-line paste), and OSC 52 (`printf '\e]52;c;%s\a' "$(printf hi | base64)"` then Cmd+V elsewhere). Empty or non-text clipboard: Cmd+V does nothing.
- Everything still starts and draws after the objc2 features were trimmed (only `NSView`, `NSWindow`, `NSGraphics`, `NSPasteboard` and the like are on now): tabs, Cmd+T, notifications.
- Cmd+Enter on a selected block (click or Cmd+Up) puts its command on the prompt, after what you typed; a multi-line command stays one paste and is not run. Nothing while a command runs or in `vim`.
- Shift+PageUp/PageDown scroll a screen, Cmd+Home/End go to the top and bottom, a selected block stays selected. In `vim` and `less` Shift+PageUp still reaches the program.
- Option+Right takes one word of the grey suggestion, also with `option_as_alt = "none"` (it sends ESC f); with no suggestion it moves a word. Try a path with your own WORDCHARS.
- Cmd+P lists `Host` names from ~/.ssh/config after the launch configs; choosing one opens a tab titled `ssh HOST` with blocks working. Add a host while Kubbur runs: it shows at the next Cmd+P.
- Cmd+Shift+T after Cmd+W, the close button and `exit`: the tab comes back in the same window, same folder and fixed title. After Cmd+Q and a restart it does not (the list is not saved).
- Window menu (after winit's own): Minimize (Cmd+M), Zoom, Enter Full Screen (Ctrl+Cmd+F) work; AppKit adds the window list and its tab items once, none doubled. Ctrl+Tab and Cmd+Shift+[ ] still switch tabs; Cmd+` still cycles windows.
- Cmd+, opens ~/.config/kubbur/config.toml in the default text editor; with the file gone it is created from the defaults first, and an existing one is never touched.
- Option+forward-delete (fn+Option+Backspace) deletes the word after the cursor in zsh.
- Cmd+Shift+W with three tabs closes all; with a command running in any of them it asks once ("Close again"), then ends them. Cmd+Shift+T brings the tabs back one by one.
- Reorder tabs by dragging within one tab bar, Cmd+Q at once, start again: is the new order kept? (Saving relies on a focus event that may not come.)

## Try on the Mac (branch metal)

wgpu is gone from the Mac build; `src/gpu/metal.rs` draws with Metal directly. Run a debug
build once (`cargo run`): objc2 then checks every message signature against the runtime and
panics on a wrong one. For the release profile: `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release`.

- Starts: a window with the prompt, no panic or error on stderr.
- Text sharpness and colours next to the other branch (same theme, same display): glyph edges,
  bold, grey text, the cursor, selection and block highlights should look identical.
- Emoji and other colour glyphs; box drawing and block elements (`printf '\u2580\u2584\u2588\u2591\u2592\u2593\n'`).
- Resizing by dragging an edge, fast and slow: no stretched text, no flicker, no black strips;
  also zooming (Cmd+- and Cmd+=) and full screen in and out.
- A second window (Cmd+N) and a dragged-out tab: both draw, each at its own size.
- Moving a window to a display with another scale (Retina and an external one): text is sharp
  on both straight away.
- Start with several restored tabs, with output in the hidden ones (`while sleep 0.1; do date; done`,
  then another tab): typing must not stall. This was the reviewer's main worry.
- A hidden window: Cmd+H, minimize, cover with another window, another Space. The terminal stays
  responsive (no one-second stalls), and draws again at once when shown.
- Long output (`seq 1 2000000`, `cat` of a big file): smooth, no stutter or missing frames.
- Memory and CPU in Activity Monitor at start, after long output, after opening and closing several
  windows, and idle (CPU 0). Compare the memory with the other branch.
