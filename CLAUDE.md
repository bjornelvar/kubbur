# Kubbur

A small, fast macOS + zsh terminal in Rust for one person: command blocks, native tabs, launch
configs, history suggestions. Speed and light weight beat features. AI is only the one-line Cmd+I
lookup; no chat, nothing more of it. README.md lists the features, keys and layout of `src/`.

## Where things stand (2026-12-28)

- Everything is on `main`, public on GitHub under MIT. `overnight` and `metal` are merged into it and can be deleted.
- Written on a Raspberry Pi. On the Mac, 0.4.0 passes all tests and lint, and a debug build (where
  objc2 checks every message signature) has been driven through tabs, windows, search, zoom, ask,
  copy, quit and restore without a complaint. Notifications need the installed app and have not.
- The Linux build has not been checked since 0.3.0: that needs Docker.
- `docs/NOTES.md` has what is left to confirm, "Try on the Mac"; delete a line once it is. It also
  says what was tried and dropped, and why.

What is left:

1. The ssh tests with bash skip themselves on a Mac, which has bash 3.2. `brew install bash` runs them.
2. The rest of the list. Most at risk: notifications from an ad-hoc signed app, the Option key
   and dead keys on an Icelandic layout, saved tabs after Cmd+Q and after dragging a tab out.

## Working on the Mac

- `./scripts/bundle.sh --install` builds and replaces /Applications/Kubbur.app. The running one
  stays the old one until it is quit. If you are running inside Kubbur, do not quit or kill
  it: ask the user to.
- To publish: raise the version, commit and push `main`, `./scripts/bundle.sh --release`, then
  `gh release create vX.Y.Z dist/Kubbur.tar.gz`. `scripts/install.sh` fetches the newest release.
- `echo $TERM_PROGRAM_VERSION` in a tab says which build it is. The build number is the number of
  commits, so commit before installing; a `+` means uncommitted changes. Raise the version in
  Cargo.toml when there is something new to use.
- `cargo run` has no app bundle: no notifications, and Menlo unless JetBrains Mono is installed.
- `./scripts/look.sh` photographs the built app in every theme, `dist/look-THEME.png`: look at them after
  a change to drawing or colours. It needs the Screen Recording permission.
- You cannot drag windows or press keys in them: do what can be scripted, then give the user short,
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
