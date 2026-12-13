# Checkers

Two players, one terminal, American (English) checkers rules. The game
logic is written in Telos (`checkers.telos`). A small Node host
(`checkers.js`, no dependencies) provides the board storage, the screen and
the keyboard.

```sh
node examples/checkers/checkers.js   # or: mise run checkers
```

```
Checkers: Black moves first. Type ? for help.

   a b c d e f g h
8    b   b   b   b  8
7  b   b   b   b    7
6    b   b   b   b  6
5  .   .   .   .    5
4    .   .   .   .  4
3  w   w   w   w    3
2    w   w   w   w  2
1  w   w   w   w    1
   a b c d e f g h
Black to move (e.g. f6-e5; ? help, q quit): f6-e5
```

## Playing

- Type a move as two squares, file then rank: `f6-e5`. `f6 e5`, `f6e5`
  and `e5xc3` also work, in any letter case.
- Jumps are typed one at a time. If the jumping piece can jump again, the
  prompt says so (`Black, jump again from e5:`) and only that piece may move.
- `?` (or `h`, `help`) prints the rules; `q` (or `quit`) resigns. End of
  input (Ctrl-D) also counts as resigning.
- `b`/`w` are men, `B`/`W` kings, `.` an empty dark square.

## Rules implemented

- 8x8 board, 12 men each on the dark squares (a1 is dark). Black starts on
  rows 6 to 8 and moves first, toward row 1; White starts on rows 1 to 3.
- Men move one square diagonally forward. Kings move one square diagonally
  in any direction.
- Jumping is mandatory: if any of your pieces can jump, you must jump.
  You may choose which jump to take (no "maximum capture" rule).
- After a jump, the same piece must keep jumping while it can (multi-jump).
- A man reaching the far row is crowned. Crowning ends the turn, even if
  the new king could jump again.
- A player with no legal move (no pieces, or all blocked) loses.

Not implemented: draws (by agreement, repetition, or the 40-move rule),
undo, a move clock, typing a whole multi-jump on one line, and saving games.
Players who want a draw can quit.

## Who does what

| Telos (`checkers.telos`) | JavaScript host (`checkers.js`) |
|---|---|
| Opening position (`new_game`, `fill_rows`) | An 8x8 array behind `Board.At` / `Board.Put` |
| Move legality and the message for each refusal (`check_move`) | Drawing the board for `Screen.Show`, printing `Screen.Say` text |
| Mandatory jumps, scanning the board (`any_jump`, `any_move`) | Reading a line, the prompt text, parsing `f6-e5` into numbers |
| Applying a move, captures, crowning, multi-jump continuation (`make_move`) | Repeating `run turn(state)` until the script says the game is over |
| Whose turn is next, win/loss, quit, help, refusing unreadable input (`turn`) | |

The host does not know the rules. It hands back whatever state tuple `turn`
returned, and parses only syntax: `a1-h8` parses fine, and the script refuses it.

## Why it is shaped this way

The example uses the interpreter as it is, with no new syntax and no
interpreter changes. Some prototype limits shaped the code:

- **No loops.** Iteration is recursion. Every Telos call nests several JS
  generator frames, and a workflow recursing a few hundred levels deep
  overflows the JS stack. So the game is not one recursive Telos loop.
  Each `turn` handles a single command and returns the next state
  `(playing, player, forced_row, forced_col, redraw)`; the host repeats
  `run turn(...)` until `playing` is false. Inside one step, recursion is
  bounded: board scans walk 8 rows of 4 dark squares. A test plays 400
  moves in one game.
- **No arrays, records or tuple access.** The script can build tuples but
  cannot take them apart, and it has no collections. So the board lives in
  the host behind the `Board` effect, and a typed move comes back one field
  at a time (`Input.FromRow`, `FromCol`, `ToRow`, `ToCol`) after
  `Input.Read` returns the command code.
- **No string operations.** Telos chooses which message to print but
  cannot build strings, so the prompt that names a square (`jump again from
  e5`) is formatted by the host from the numbers the script passes to
  `Input.Read`.
- **No `/` or `%`.** Dark squares are walked by alternating the first column
  (`3 - first`), not by testing parity.
- **Eager functions cannot perform effects.** Pure helpers (`owns`,
  `may_go`, `crown_row`, ...) are eager; anything that reads the board is a
  workflow (`-> Effect<..., Board>`) called with `run`.

## Tests

`test/checkers.test.js` (part of `mise run test`) covers the opening position,
each refusal message, kings, mandatory and multi-jumps, crowning ending a
capture turn, losing with no moves, input parsing, scripted games through
the real host loop (invalid input, multi-jump to a win, end of input, a
400-move game), and a smoke test that pipes input into the CLI.
