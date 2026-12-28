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
4. **Fewer dependencies.** Trim features first (objc2-app-kit and friends default to
   everything; alacritty_terminal's serde). Then log, env_logger, pollster, arboard on
   the Mac, bytemuck's derive.
5. **Metal renderer** on branch `metal`: replace wgpu on the Mac with objc2-metal
   directly. Linux keeps wgpu, so tests still run here.
6. **Bug hunt and speed.** Reviewers read one area each and report only defects they
   can demonstrate. Profile the output path.
7. **Ideas**, best first, judged against "What Kubbur is for".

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

## Tried and dropped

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
