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
Black to move (? help, q quit): f6-e5
```

## Playing

- Type a move as two squares, file then rank: `f6-e5`, `f6 e5`, or
  `f6e5`. These forms work for steps and jumps. Use `x` only for jumps,
  as in `e5xc3`. Letter case does not matter.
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

[checkers.ts](checkers.ts) loads the script, runs `play()` once through the
bindings `telos bind --target typescript` generated in [bindings/](bindings/) (and
`--target effect-ts` beside them; `mise run bind:examples` regenerates both, see
[telos-bind.md](../../docs/telos-bind.md#typescript-and-effect-ts)) and connects two
operations to stdin and stdout:

```telos
effect Terminal =
    | ReadLine -> String?
    | Write(text: String) -> Unit
```

Node passes each line without its ending, and `parse` goes through it with
`String.scalars`. A blank line is `Some("")`; EOF is `None`. The game rejects
the blank line and treats EOF as resignation. `Write` adds nothing, so the game
can put a prompt and the player's reply on the same line.

Try a short game with a capture:

```sh
printf 'f6-e5\nc3-d4\ne5xc3\nquit\n' | mise run checkers
```

Black lands on c3, the white man on d4 disappears, and White quits.

## Inside [checkers.telos](checkers.telos)

- **Board.** A `Board` is a `List<List<Piece?>>`: `empty_board()` is
  `List.filled(8, List.filled(8, None))` and `new_board()` places the men on
  it. A cell is `None` or contains a `Man` or `King` belonging to `Black` or
  `White`. Squares count rows and columns from 1 and lists index from 0, so
  `cell` reads `board[row - 1][col - 1]` and `put` assigns that place in a
  `mut` copy and returns it; the original board never changes
  ([indexed lists](../../docs/indexed-lists.md)). Off-board reads return
  `None`; writes outside the playable squares leave the board unchanged.
- **Commands.** `parse` matches characters as they arrive. For instance,
  `h` alone means help, but `h6` starts a move. `x` requires a two-square
  diagonal. The rules decide whether there is a piece to capture.
- **Turns.** `play` installs `checkers(Black, new_board())` once. It's a
  `Machine` of [`std/machine`](../../lib/std/README.md#stdmachine) that stores the
  turn and board together as a `Position`, and `turn` answers each request. `Game.Turn` tells the
  UI who is choosing a move, which piece must keep jumping, or how the game
  ended. `Game.Snapshot` gives the UI an immutable board to draw.
- **Rules.** Move searches and typed moves share `check_path`. A search for
  `JumpsOnly` determines whether a step is forbidden or a capture must
  continue. An `AnyMove` search checks whether the next player can move.
- **Transitions.** A rejected move leaves the entire position unchanged.
  A successful move commits a new position and replies `Moved` or `Crowned`.
  Only the UI prints the announcement, so the rules need no terminal.
- **Outcome.** `play_game` reads `Game.Turn` once per iteration. When it sees
  `Over(outcome)`, it prints the result and returns the outcome. For example,
  `Won(Black, Resignation)` means White quit; `Won(Black, NoLegalMoves)`
  means White had no move.

## Checking the example

```sh
mise run telos:check examples/checkers/checkers.telos
mise run test
```

[`test/checkers.test.js`](../../test/checkers.test.js) loads the game
with small Telos fixtures for captures, crowning, blocked positions and
other rules. It also checks the parser, board drawing, the `Terminal`-only
contract, 400- and 2,000-move games in one run and the CLI with piped
input. Native and Wasm tests drive the same game using text alone.
