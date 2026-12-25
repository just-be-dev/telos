# Downloads in the terminal

A list of files on the whole terminal. Three of them load at the same time, and the rest wait for their turn.

```sh
mise run example:tui
```

```text
 Downloads 1 of 12 files are here                              3 loading  00:02
╭─ Files ──────────────────────────────────────╮╭─ field-recording.wav ────────╮
│ ▸ ⠧ field-recording.wav     ━━━━───────  43% ││ 2.6 MB of 6.2 MB             │
│   ✓ 東京の夜景.jpg          ━━━━━━━━━━━ 100% ││ loading                      │
│   ⠧ archive-2019.tar.gz     ━━━━━━━────  65% │╰──────────────────────────────╯
│   ⠧ 한국어 사전.epub        ───────────   0% │╭─ Log ────────────────────────╮
│   … sourdough 🍞 notes.md   ───────────   0% ││ 00:00 東京の夜景.jpg starts  │
│   … brooklyn-map.pdf        ───────────   0% ││ 00:00 archive-2019.tar.gz s… │
│   … résumé.docx             ───────────   0% ││ 00:02 東京の夜景.jpg is here │
│   … synth-demo.flac         ───────────   0% ││ 00:02 한국어 사전.epub star… │
╰────────────────────────────────────────── ↓ ─╯╰────────────────────────── ↑ ─╯
 ↑↓ move  enter start or stop  a all  q quit
```

- `↑` and `↓`, or `k` and `j`, move. `Home` and `End` go to the ends.
- `Enter` starts a file, or stops it. A stopped one goes on where it was.
- `a` starts everything, and `q` quits.

The network is made up, so nothing is downloaded. `archive-2019.tar.gz` breaks off two thirds in. `Enter` tries again.

## Who does what

The program says what is on the screen, and the host decides how it gets there. Two effects are all that is between them:

```telos nofmt (a part of tui.telos)
pub effect Terminal =
    | Open -> ()
    | Close -> ()
    | Show(screen: Node) -> ()
    | Key -> Key

pub effect Timer =
    | After(milliseconds: Int) -> ()
```

| File | What |
| --- | --- |
| [tui.telos](tui.telos) | What a screen is made of, functions to write one, and the two effects. It knows nothing of downloads |
| [downloads.telos](downloads.telos) | The program: its state, its messages, its tasks and its screen |
| [downloads_test.telos](downloads_test.telos) | Keys in, screens out, without a terminal |
| [host/screen.ts](host/screen.ts) | Draws a screen into cells and writes the difference between two drawings |
| [host/terminal.ts](host/terminal.ts) | Answers `Terminal` and `Timer` with a real terminal |
| [host/keys.ts](host/keys.ts), [host/width.ts](host/width.ts) | What the bytes of a key mean, and how many cells a character takes |
| [bindings/](bindings/) | From `telos bind --target typescript` (`mise run bind:examples` regenerates them) |

To write another program, keep `tui.telos` and `host/`.

## A screen

A screen is a value. Statements describe it, in the style of [lib/ui](../../lib/ui/README.md), so `for`, `match` and calls work in the
middle of it:

```telos
import tui

fn shelf(books: List<String>, at: Int) -> tui.Node {
    tui.screen {
        tui.scrolling("Books", .Share(1), at) {
            for book in books {
                tui.text(book)
            }
        }
        tui.text(" q quit")
    }
}
```

`Share(1)` takes a share of what is left, `Cells(12)` that many cells, and `Fit` what it needs. Sizes in cells are never the program's
problem: it isn't told how large the terminal is, and it isn't asked when that changes. The host draws the last screen again.

It doesn't use lib/ui itself. That is made for a page: elements and attributes of HTML, events that belong to an element, and a loop that waits
for one event at a time. A terminal has none of the first two, and here the clock and the downloads have news as well.

## The tasks

Every download is a task, and so are the keys and the clock. They leave messages in one inbox ([std/inbox](../../lib/std/README.md)). `run`
takes them out one by one: `update` gives the next state and what to start or stop, and `view` the screen.

- **Stopping one.** `download` waits for a delegated task (spec §9.6), and whoever resolves it first says how the download ended: the one
  that loads, or `run`, when someone presses `Enter`. Then the other is cancelled.
- **Hanging up.** A connection is held by a `bracket`, so it is closed after the last piece, an error, a stop and a quit alike.
- **Quitting.** `run` leaves its scope, which cancels all downloads and waits until they have hung up.

## Giving the terminal back

`full_screen` is a `bracket` too. It closes the terminal however the program ends. Ctrl-C and signals cancel the run, so the downloads
hang up first and the terminal comes last. The host keeps a second way for what a program can't do itself: it also restores the terminal
when its own process ends. A second Ctrl-C doesn't wait for the downloads. Only `kill -9`
leaves the terminal as it is, and `reset` helps then.

## Trying it without a terminal

A terminal is an effect, so a test can be one. `Scripted` in [downloads_test.telos](downloads_test.telos) answers `Key` from a list and
keeps what `Show` gets:

```telos nofmt (a part of downloads_test.telos)
test("stops a download, and goes on with it") {
    let played = play([
        Press(Enter),
        See("210 kB of 6.2 MB"),
        Press(Enter),
        See("stopped, enter goes on"),
        Press(Enter),
        See("▸ ✓ field-recording.wav [6200/6200] 100%"),
    ])
    expect_equal(played.left, 0)
    expect_equal(played.notes, ["open", "connect", "hang up", "connect", "hang up", "close"])
}
```

`See` waits for a screen with that line. The test answers `Timer` too, so half a minute of downloads takes a few milliseconds.

```sh
mise run telos test examples/tui       # the program
npx vitest run test/tui.test.ts        # the host: drawing, keys and giving the terminal back
```

## Drawing

- **No flicker.** Only cells that changed are written, about 30 bytes when a spinner turns, and all at once for terminals that know
  synchronized output.
- **Wide characters.** `東`, `🍞` and `👩‍👩‍👧` take two cells each. Terminals disagree about some of them, so the cursor is placed again after each.
- **Text can't move the cursor.** A control character in a file's name is drawn as a dot.

Not here: a mouse, text fields, colors beyond the terminal's own, text that runs from right to left, and Ctrl-Z.
