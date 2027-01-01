<img src="docs/icon.png" width="128" alt="">

# Kubbur

A small, fast macOS terminal with command blocks. No account, no telemetry. The only thing it
goes online for by itself is the number of the newest version, see [Updating](#updating).

## Install (on the Mac)

    curl -fsSL https://raw.githubusercontent.com/bjornelvar/kubbur/main/scripts/install.sh | bash

Needs macOS 12 or later, Apple or Intel. Without admin rights the app goes to
`~/Applications`. Use this rather than downloading in a browser: the app is not signed by Apple, so
macOS blocks a copy that came through one.

### Updating

Type `/update` in a tab. It installs the newest version if yours is older, then asks whether to restart
Kubbur. Your tabs come back, but what was running in them ends. Nothing updates by itself.

Each time Kubbur starts it asks GitHub for the newest version number in the background, after the windows
are open. If there is a newer one, the next start says so in one grey line.

### Or build it

Needs macOS 12 or later, Rust 1.88 or later ([rustup.rs](https://rustup.rs); `rustup update` if
yours is older) and the Xcode command line tools (`xcode-select --install`). In the folder with
this file:

    ./scripts/bundle.sh --install     # builds and copies Kubbur.app to /Applications

It says what is missing if something is.

To try it without installing: `cargo run --release`.

Which build is running: **Kubbur > About Kubbur** says "Version 0.3.0 (27)", where 27 is the
build and goes up with every commit. `echo $TERM_PROGRAM_VERSION` in a tab adds the branch and commit.

## Keys

| Key | |
| --- | --- |
| Cmd+T / Cmd+N / Cmd+W | new tab / new window / close |
| Cmd+Shift+W | close the window with all its tabs (asks once if commands are running) |
| Cmd+, | open `~/.config/kubbur/config.toml` in your text editor (created from the defaults if missing) |
| Cmd+M, Ctrl+Cmd+F | minimize, full screen (the Window menu also has Zoom and AppKit's tab items) |
| Click in the line you are typing | move the cursor there (zsh, and bash over ssh) |
| Option+Backspace / Option+Delete | delete the word before / after the cursor |
| Cmd+Shift+T | reopen the last closed tab (folder and fixed title, not the commands; the last 10) |
| Cmd+1…9, Ctrl+Tab, Cmd+Opt+←/→ | switch tab |
| drag a tab | reorder, pull out into a window, drop into another |
| Shift+PageUp / PageDown, Cmd+Home / End | scroll a screen, or to the top or bottom (not in full-screen programs) |
| Cmd+↑ / Cmd+↓, or click | select a block |
| ↑ / ↓ while a block is selected | the block above / below; ↓ past the last one, or Esc, goes back to the prompt |
| Cmd+C | copy the selected text, or the selected block's command and output (without the icons `eza` and the like print) |
| Cmd+Shift+C | copy the selected block's command |
| Cmd+V | paste; with a picture on the clipboard, programs that take pictures (Claude Code) are told to fetch it |
| Cmd+Enter | put the selected block's command on the prompt (never runs it) |
| → or End | accept the grey history suggestion |
| Option+→ | accept one word of it (as zsh's forward-word, so your `WORDCHARS` count) |
| Cmd+F | search; Enter or Cmd+G for the next match up, Shift for down, Esc closes |
| Cmd+I | ask "how do I…" |
| Cmd+P | open a launch config, or a tab running `ssh HOST` for a host in `~/.ssh/config` |
| Cmd+K | clear |
| Cmd+plus / minus / 0 | text size |
| Cmd+click | open a link (holding Cmd over it shows where it goes) |

The title bar says where you are, `📁 kubbur - ~/GitHub/app`, or what is running there,
`🐳 docker build - ~/GitHub/app`: the program and its subcommand, never its arguments. Tabs show the
short form. A program that sets a title of its own keeps it, and so does a launch config.

When Kubbur starts, the first tab has an Icelandic word on top, how to say it and what is inside it.
There is a new one each day, the same for everyone; the list is [src/words.txt](src/words.txt), and
`scripts/words.sh` goes through it.
`word_of_the_day = false` turns it off.

If you list files with [eza](https://eza.rocks), folders have an icon with `--icons` and other icons
are left out. In a git repository, what git ignores is paler. A theme or an `eza` function of your own
turns that off.

Some commands look better than usual when you type them on this Mac (not over ssh):

- `cat FILE` has line numbers, which are never copied, and colours if you have [bat](https://github.com/sharkdp/bat)
  (`brew install bat`; `BAT_THEME` picks others than the terminal's own). With an option, in a pipe or a script,
  for binary files and those over 1 MB, it is the plain `cat`.
- `less` ends by itself if all fits on the screen, and has the colours of `bat` too, but not for `.log` files.
- `grep`, `diff` and `man` have colours.

`command cat FILE` is the plain one, once. An alias or function of your own with one of these names turns
Kubbur's off: `alias cat='command cat'`.

While `ssh` runs, the window has a background of its own for that machine, always the same one. The
name picks from 12 colours, and hosts in `~/.ssh/config` do not share one until there are more than
that. Choose your own under `[tints]`, for a host or for a folder and all inside it:

    [tints]
    production = "#2a1515"
    "~/GitHub/app" = "#15202a"

The automatic ones are never red. `ssh_tint = false` turns them off and keeps those you chose.

Failed commands get a red edge and their exit code; anything over a second shows
how long it took. When you scroll into long output its command stays pinned at
the top; click it to jump there.

When a command that took at least `notify_after` seconds (default 10, 0 is off)
ends while you are looking at another tab or app, its tab title gets a ✅ (or ❌
if it failed) until you come back. If another app is in front, the Mac also shows a
notification with the program and how it went, never its arguments. Notifications need the installed app
(`bundle.sh --install`); under `cargo run` the Dock icon bounces instead.
Ending an ssh session itself is not announced, but commands inside it are.

While a program on this Mac asks for a password (`sudo`, `ssh`), Kubbur turns on macOS's secure
keyboard entry, so no other app can read what you type. It goes off when you are done or look
elsewhere. A `sudo` at the far end of ssh cannot be noticed from here.

## Ask

Cmd+I takes one question and returns one command. Enter puts it on your prompt;
it is never run for you. Kubbur just runs the program in `ask.command`, which by
default is the `claude` CLI with your existing login. Only the question, "macOS"
and "zsh" are sent. Point it at a local model or set it to `[]` to turn it off.

## Config

`~/.config/kubbur/config.toml`, all optional. `kubbur --print-config` or
[examples/config.toml](examples/config.toml) shows every setting with its default.

Launch configs go in `~/.config/kubbur/launch/NAME.toml`; see
[examples/launch/work.toml](examples/launch/work.toml). Commands in `run` are
typed one at a time, each when the previous one is done. After `ssh HOST`, the rest
run on that machine.

Cmd+P also lists the hosts named on `Host` lines of `~/.ssh/config` (plain names only, no
wildcards, no `Include`), after the launch configs and marked `ssh`. A launch config named
like a host replaces it. Choosing a host opens a tab and types `ssh HOST` into it, so blocks work.
The file is read each time the list opens.

Starting Kubbur with no DIR and no `--launch` reopens the windows and tabs that were
open when it quit (also after a crash), each in its folder and with its
fixed title. Commands are not rerun and scrollback is not kept. Closing the last tab
yourself, with Cmd+W or `exit`, means there is nothing to restore next time. It is
kept in `session.toml` next to Kubbur's other data; a second copy running at once
neither restores nor saves. `restore = false` turns it off. Starting
with a DIR or `--launch` leaves the saved tabs alone.

## How it works

Rust's standard library and what macOS comes with, no crates. CoreText rasterises the glyphs, Metal draws them
in one draw call, and nothing is drawn unless something changes. The Linux build exists only for testing: Xlib,
FreeType and the CPU.

- `shell/`: zsh integration, loaded through `ZDOTDIR` so no dotfile is touched. It
  marks prompts and commands with OSC 133. `remote.sh` and `kubbur.bash` are the ssh side.
- `src/osc.rs`: picks those marks out of the output stream.
- `src/blocks.rs`: tags prompt cells with a block id. The tag lives in the grid, so
  blocks stay correct through scrolling and resizing.
- `src/numbers.rs`: the line numbers of `cat`.
- `src/term/`: the terminal itself: what the escape sequences do to the grid and its scrollback.
- `src/session.rs`: the program in a tab and its threads. `src/pty.rs`, `src/sys.rs`: the C calls for that.
- `src/tab.rs`: one window's input and drawing. `src/window/`: windows, keys and the mouse, for AppKit and Xlib.
- `src/restore.rs`: the saved tabs. `src/toml.rs`: reads the config files. `src/render.rs`: glyph atlas and drawing.
  `src/fonts/`: CoreText and FreeType. `src/gpu/`: Metal, and the CPU on Linux.
- `src/objc.rs`: how AppKit and Metal are called. `src/mac.rs`: native tabs, menus, the clipboard, notifications.

Blocks and suggestions need zsh on the Mac.

## SSH

`ssh HOST` keeps blocks working on the other machine, and Cmd+I answers for that
machine's system and shell. Nothing needs installing there: Kubbur wraps `ssh` and
sends its integration along as the command to run. That unpacks into a private temp
folder, which is deleted once the shell has read it, and starts your login shell.

- bash 4.4+ and zsh get blocks; zsh gets suggestions too. fish 4 marks its own
  prompts. Any other shell is a plain login.
- Only interactive logins are touched, not `ssh HOST command`, tunnels, git or scp.
- `ssh -G` is run first to see what kind of login it is, so a `Match exec` command in
  your ssh config runs one extra time.
- An `ssh` alias or function of your own is left alone, and then there are no blocks. In a function, call
  `_kubbur_ssh "$@"` instead of `command ssh "$@"` when it exists (`(( $+functions[_kubbur_ssh] ))`).
- Devices that are not Unix machines (routers, switches) may reject the command. Use
  `command ssh HOST` for those, or set `ssh = false` under `[shell]`.
- Not covered: a second `ssh` from the remote machine, `sudo -i`, `docker exec`, and
  shells inside tmux.

## Development without a Mac

    docker compose run --rm dev                                              # tests
    docker compose run --rm dev cargo test --test app                        # only those that drive the app
    docker compose run --rm dev cargo check --target aarch64-apple-darwin    # macOS types
    docker compose run --rm dev scripts/shot.sh SCENARIO                     # drive and screenshot

The container runs a Linux build. It has no native tabs; each tab is a window.

## License

MIT, see [LICENSE](LICENSE). Two fonts come along: JetBrains Mono, under the
[Open Font License](assets/fonts/OFL.txt), and a folder and the shapes prompts are
built from, out of Symbols Nerd Font, under [MIT](assets/fonts/NerdFonts-LICENSE.txt).

Parts of the code follow libraries that Kubbur used to be built with. They are listed in [docs/CREDITS.md](docs/CREDITS.md).

Most pronunciations of the words of the day are from two dictionaries under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), changed only in notation: the
[Icelandic Pronunciation Dictionary for Language Technology](https://github.com/grammatek/iceprondict)
(Anna Björk Nikulásdóttir, Bjarki Ármannsson, Bryndís Bergþórsdóttir, Eiríkur Rögnvaldsson) and the
[General Icelandic pronunciation dictionary for ASR](https://repository.clarin.is/repository/xmlui/handle/20.500.12537/199)
(Reykjavik University).
