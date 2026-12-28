# Kubbur

A small, fast macOS + zsh terminal in Rust for one person: command blocks, native tabs, launch
configs, history suggestions. Speed and light weight beat features. AI is only the one-line Cmd+I
lookup; no chat, nothing more of it. README.md lists the features, keys and layout of `src/`.

## Where things stand (2026-12-28)

- Everything is on `main`. `overnight` and `metal` are merged into it and can be deleted.
- Written on a Raspberry Pi, where the Mac code could only be type-checked. The user has run
  0.3.0 build 35 on the Mac: it starts and Metal draws. Little else is confirmed there.
- So the job on the Mac is to run it for real. `docs/NOTES.md` has the list, "Try on the Mac";
  delete a line once it is confirmed. It also says what was tried and dropped, and why.

Do these first:

1. `cargo test` and `cargo clippy --all-targets -- -D warnings` natively, which has never been
   done. Some failures will probably be the tests' fault: the ssh ones use `/bin/bash`, which is
   3.2 on a Mac and has no blocks (they need 4.4), and one sets `C.UTF-8`. The leak test counts
   in `/proc`, so on a Mac it passes without checking anything. Fix or skip those for the Mac
   without weakening them on Linux.
2. `cargo run` once: a debug build makes objc2 check every message signature, and panics on a
   wrong one. `src/gpu/metal.rs` and `src/mac.rs` have never been through that as far as we know.
3. The open question: `ls` gives the user one long list instead of columns. On Linux it makes
   columns that follow the width. Suspects: the Mac's `ls` makes every column as wide as the
   longest name, or an alias. In Kubbur, in such a folder: `type ls; stty size;
   ls | awk '{print length}' | sort -n | tail -1`. A wrong width is our bug. If it is a long
   name, a small `ls` function for `.zshrc` was offered, not agreed.
4. The rest of the list. Most at risk: hidden tabs with output while typing in another (no
   one-second stalls), notifications from an ad-hoc signed app, copy and paste, the Option key
   and dead keys on an Icelandic layout, saved tabs after Cmd+Q and after dragging a tab out.

## Working on the Mac

- `./scripts/bundle.sh --install` builds and replaces /Applications/Kubbur.app. The running one
  stays the old one until it is quit. If you are running inside Kubbur, do not quit or kill
  it: ask the user to.
- `echo $TERM_PROGRAM_VERSION` in a tab says which build it is. The build number is the number of
  commits, so commit before installing; a `+` means uncommitted changes. Raise the version in
  Cargo.toml when there is something new to use.
- `cargo run` has no app bundle: no notifications, and Menlo unless JetBrains Mono is installed.
- You cannot see or drag windows: do what can be scripted, then give the user short,
  numbered steps to try, a few at a time.
- `~/.config/kubbur/` is the user's own config and saved tabs. Use another `XDG_CONFIG_HOME` for tests.
- `scripts/check.sh` (tests three times, lint for both systems) and `scripts/shot.sh` need Docker;
  they are how the Linux build is checked.

## Rules

- One commit per change. A bug fix comes with a test that failed before it, where it can be tested.
- No new dependencies; removing one is welcome when what replaces it is small and clear.
- Release builds abort on a panic, which closes every tab: nothing a program prints, and no
  window size, may cause one. `src/session/fuzz.rs` tests that.
- Shell integration runs in the user's own shell: never change their options, and keep the ssh
  command under 8500 bytes (tested).
- Style: as the files around it. Short, plain comments that say why.

## Graphify (local only)

`graphify-out/` holds a graph of the code, ignored through `.git/info/exclude`. Use it to find where
to read before opening whole files: `graphify outline FILE`, `graphify def NAME`,
`graphify callers NAME`, `graphify query "..."`. It misses some method calls, so check callers with
grep before changing a function. After changing code, run `graphify update` with the repo's path.

Everything stays on this machine: never use `/graphify`, `extract`, `label`, `add`, `clone`, `prs` or
its Claude plugin, which go online, and do not install its hooks. `graph.html` loads a script from the web.
