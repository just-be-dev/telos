# Checkers

Two players, one terminal, American (English) checkers rules.
Telos keeps the board, checks moves, reads commands and draws the game.
Node only connects the game to the terminal.

```sh
mise run checkers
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

## What the host does

[checkers.js](checkers.js) loads the script, runs `play()` once and connects
two operations to stdin and stdout:

```telos
effect Terminal =
    | ReadLine -> List<String>?
    | Write(text: String) -> Unit
```

Telos can iterate a list but can't split a string into characters. Node
passes each line as a list of Unicode characters, without the line ending.
A blank line is `Some([])`; EOF is `None`. The game rejects the blank line
and treats EOF as resignation. `Write` adds nothing, so the game can put a
prompt and the player's reply on the same line.

Try a short game with a capture:

```sh
printf 'f6-e5\nc3-d4\ne5xc3\nquit\n' | mise run checkers
```

Black lands on c3, the white man on d4 disappears, and White quits.

## Inside [checkers.telos](checkers.telos)

- **Board.** `play` installs `board()` for the game. Its private `rows` is
  `List.filled(8, List.filled(8, 0))`: eight rows of eight integers. A man
  is `1` for Black or `-1` for White, a king is twice that, and `0` means
  empty. `Board` counts rows and columns from 1 and lists index from 0, so
  `Board.At` reads `rows[row - 1][col - 1]` and `Board.Put` assigns to the
  same place, which replaces one cell and leaves the other rows alone
  ([indexed lists](../../docs/indexed-lists.md)). `render` reads the same
  board as the move checks.
- **Commands.** `parse` matches characters as they arrive. For instance,
  `h` alone means help, but `h6` starts a move. Spaces or tabs can surround
  a move or separate squares. `step` matches the result: `Help`, `Quit`,
  `Unreadable`, or `Move(from_row, from_col, to_row, to_col)`. A move like
  `a1-h8` parses fine; the rules decide whether it's legal.
- **Turns.** `play_from` installs the `game` machine once and calls `step`
  in a `while` loop until `Game.Winner` answers `Ok(winner)`. Each turn
  starts in `Choosing`. A capture with a follow-up enters `Jumping`;
  `prompt(Game.Turn)` names the piece that must jump again. Resignation
  or a player running out of moves takes the machine to `Over`.
- **Move rules.** Each live state groups its own `Move` clause with its
  read-only replies. Both call `check_squares`, then `check_path`, which
  returns a `Step` or a `Jump` carrying the captured square. Only `Choosing`
  scans for mandatory jumps on a step; `Jumping` checks the source square
  and rejects every step.
- **Transitions.** Naming `TurnState` lets both clauses share `apply_move`,
  which returns the next state. `start_turn` checks for a loss both at the
  opening and when play passes to the opponent.
- **Refusals.** All fallible checks finish before the first board write, so
  an `IllegalMove(reason)` leaves both the board and the turn unchanged.
  The game prints the reason and asks the same player again.

## Checking the example

```sh
mise run telos:check examples/checkers/checkers.telos
mise run test
```

[`test/checkers.test.js`](../../test/checkers.test.js) loads the game
with small Telos fixtures for captures, crowning, blocked positions and
other rules. It also checks the parser, board drawing, the `Terminal`-only
contract, 400- and 2,000-move games in one run and the CLI with piped
input. Native Rust and Wasm tests drive the same game using text alone.
