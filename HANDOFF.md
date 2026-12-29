# Handoff

Where the work stands, for whoever picks it up next, on the Mac or on the Raspberry Pi.

- **Before anything else:** `git pull`, then read this file.
- **Before you stop:** bring it up to date and commit and push it with your work. Say what you did,
  what you left, and what you are unsure about. Replace what is old, so that it stays about a page.
- Work on the branch named here. Only the Mac, with the user there, merges into `main` and publishes.

## Now (2026-12-29)

`main` is 0.8.0, published, plus fixes for the tests in the container that no release needs.
On the Mac all tests and lint pass. The Linux build has not been checked since 0.3.0.

| Who | Branch | What |
| --- | --- | --- |
| Pi | `fewer-crates` | the task below |
| Mac | `main` | nothing under way |

## Task for the Pi: fewer crates, faster builds

1. `docker compose build`, then `scripts/check.sh bench`. Fix what fails first, one commit per fix, and keep
   the numbers it prints: they are what later changes are compared with.
2. Measure a build from nothing, and one after touching `src/main.rs`, before and after each change:
   `cargo build --release --locked --timings` with an empty `CARGO_TARGET_DIR`.
3. Remove crates where what replaces them is small and clear. One commit per crate, with the number of
   crates, build time and binary size before and after in its message. `check.sh` passes for each.
4. A change that gains nothing you can measure is dropped, with a line in `docs/NOTES.md` under
   "Tried and dropped". Read that list first: some crates have been tried already.

The Pi can only type-check the Mac code. List here what has to be tried on the Mac before merging.

### What is known, measured on the Mac at 0.8.0

- Crates: 76 in the Mac app, 117 in the Linux build. Most of the difference is `wgpu` and `arboard`, which
  are only for testing on Linux. The app is what counts.
- From nothing: release 17 s, debug 7 s. After touching `main.rs`: release 8 s, debug 0.5 s.
- Kubbur itself is 8.7 s of the release build, with `lto = "thin"` and `codegen-units = 1`. Crates build side by
  side before that, so removing small ones hardly shows. Next are `regex-automata` with `regex-syntax` (8 s
  together), then the two versions of `objc2-foundation` and `objc2-app-kit`.

Crates that would go with each one that we ask for:

| Crate | Takes along | Notes |
| --- | --- | --- |
| `alacritty_terminal` | about 19 | The emulator, so it stays. It alone pulls in `regex-automata`, for a search that Kubbur does not use. See if it can be left out without keeping a copy of the crate. |
| `winit` | about 16 | Uses `objc2` 0.5 where Kubbur uses 0.6, so both are built. See if a newer release ends that. |
| `toml` | about 10 | Reads the config and launch files, writes the saved tabs. A parser of our own must read every config that works today. |
| `crossfont` | about 6 | Also on `objc2` 0.5. Calling CoreText directly is Mac-only code, which the Pi cannot run. |

## Open

- Notifications: macOS accepts and delivers them, seen in its log. The banner itself has not been seen, as Do Not
  Disturb was on.
- Five ssh tests skip themselves on the Mac, whose bash is too old. They run in the container.
- What else to try by hand on the Mac is in `docs/NOTES.md`.
