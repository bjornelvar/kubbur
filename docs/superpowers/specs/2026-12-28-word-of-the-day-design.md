# Word of the day

An Icelandic word in the first tab of the day, in place of macOS's "Last login" line.

## Why

"Last login: Mon Dec 28 20:41:15 on ttys006" says nothing worth reading. The spot can carry some of
Kubbur's character instead: something that makes an Icelander think "huh, that's cool", and shows
everyone else how long and how literal Icelandic words are.

## What it looks like

    tölva · TUHL-va · [ˈtʰœlva]
    computer, from tala (number) + völva (prophetess)

The word is bold in the theme's yellow, the pronunciations are dim, and the meaning is plain text.
It is ordinary output above the first prompt: it scrolls away, can be selected, and a long word wraps.

## How it behaves

- It shows in the first tab opened each day, by the Mac's own clock and time zone. Other tabs start clean.
- Everyone gets the same word on the same day: the day's number picks from the list, which starts
  over at its end.
- "Last login" goes away in every tab, whether or not the word is on. The same switch also silences
  `login`'s "You have mail" and the system's message of the day (`/etc/motd`).
- `word_of_the_day = false` in config.toml turns the word off. It is on by default.
- Inside ssh sessions nothing changes.

## The words

- About 100, chosen for what is inside them: compounds with a surprising literal meaning (`rafmagn`,
  amber power), words with no English counterpart (`gluggaveður`), and a few absurdly long ones.
- Each has the word, a rough English spelling, IPA, and a meaning in English of one short line that
  gives the parts where there are any.
- The text is our own, so the list is under the same MIT licence as the rest.
- The IPA is checked against the CC BY 4.0 pronunciation dictionary at CLARIN-IS where it has the
  word. Origins are checked against a source where one can be found; one that is only folk etymology
  is dropped or says so.
- Claude drafts the list and marks what could not be checked. The user reads all of it before it
  ships and cuts what is wrong or dull.

## How it is built

- `src/words.txt`: one word per line, four fields with tabs between them, built into the program.
- `src/word.rs`: picks the word for a day and lays it out. The last day shown is kept in a small
  file in Kubbur's data folder. If that cannot be read or written, nothing breaks: the word may
  show again.
- The text goes to the terminal before the shell's first output, the way the note about a missing
  shell does now (`Session::spawn`).
- With no `shell.program` set, Kubbur starts `/usr/bin/login` itself, as alacritty_terminal does
  now, but with `-q` always on.
- No new dependencies and no network.

## Tests

- Every line of the list has four fields that are filled in, and no word is there twice.
- The same day gives the same word, the next day another, and any day number gives some word.
- The word shows once a day, again the next day, and never when it is turned off.
- A login shell still starts as one, without "Last login".

## Approaches

- **Our own list (picked).** Every word earns its place, and there is no licence to follow. Someone
  has to choose and check them.
- A ready-made dictionary: tens of thousands of words, most of them dull. ISLEX allows no changes
  and no commercial use, and no licence was found for the Dictionary of Modern Icelandic.
- Fetching a word each day: never runs out, but uses the network at startup and has nothing to show offline.

## Not part of this

CPU and usage numbers, statistics about your commands, audio, words in other languages, a command
to show the word again, theme changes, and the script that takes pictures of the terminal.
