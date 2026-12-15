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
| Opening position (`new_board`, `fill_rows`) | An 8x8 array behind `Board.At` / `Board.Put` |
| Move legality and the message for each refusal (`check_move`) | Drawing the board for `Screen.Show`, printing `Screen.Say` text |
| Mandatory jumps, scanning the board (`any_jump`, `any_move`) | Reading a line, the prompt text, parsing `f6-e5` into numbers |
| Applying a move, captures, crowning (`apply_move`) | One call: `play()` (or `play_from(player)` on a prepared board) |
| Whose turn it is, the forced piece, win/loss, resigning (the `game` machine) | |
| Reading commands, help, refusing unreadable input, the end messages (`step`, `play`) | |

The host does not know the rules and keeps no game state. It parses only
syntax: `a1-h8` parses fine, and the script refuses it.

## The turn machine

Turn control is a §6.5 machine, the spec's §6.5.1 example in the
prototype's Int encoding:

```telos
machine game(first: Int) for Game {
    state =
        | Choosing(player: Int)
        | Jumping(player: Int, row: Int, col: Int)
        | Over(winner: Int)

    initial if any_move(first) { Choosing(first) } else { Over(opponent(first)) }

    Choosing(player), Move(from_row, from_col, to_row, to_col) => { ... }
    Jumping(player, row, col), Move(from_row, from_col, to_row, to_col) => { ... }
    Choosing(player) | Jumping(player, _, _), Resign => Over(opponent(player))

    Choosing(player) as s {
        Winner => fail(InProgress)
        Turn => (s, (player, 0, 0))
    }
    Jumping(player, row, col) as s { ... }
    Over(winner) as s {
        Move(_, _, _, _) => fail(GameOver)
        Resign => s
        Winner => (s, winner)
        Turn => (s, (0, 0, 0))
    }
}
```

- `Game.Move` answers `Result<Unit, IllegalMove | GameOver>`. A refused
  move fails with `IllegalMove(reason)` before anything touches the board,
  so the state and the board stay as they were.
- A jump that can continue moves to `Jumping` with the piece's square; only
  that piece may move until the jump ends. Otherwise the turn passes, or the
  game is `Over` when the opponent has no legal move.
- `Game.Resign` ends the game for whoever is to move (also mid-jump).
  `Game.Winner` is `Err(InProgress)` until then.
- `Game.Turn` answers `(player, forced_row, forced_col)`, which `step` hands
  to `Input.Read` unopened so the host can word the prompt.

`play` installs the machine once (`... with game(1)`) and
answers commands inside that one installation until the game is over.

## Why it is shaped this way

The example uses the interpreter as it is. Some prototype limits shaped the
code:

- **No loops.** Iteration is recursion, and every Telos call nests several
  JS generator frames: recursing once per command overflows the JS stack
  after a few hundred commands. The game is still one Telos run inside one
  machine installation, but the loop is a doubling recursion:
  `rounds(k)` answers up to 2^k commands with recursion only `k` deep, and
  `keep_playing` calls it with `k = 0, 1, 2, ...`. A game of `n` commands
  nests about `2 * log2(n)` calls. A test plays 2000 moves in one run; the
  same game with one recursion per command overflows. Inside one command,
  recursion is bounded: board scans walk 8 rows of 4 dark squares.
- **`match`, but no records or tuple access.** `match` takes a `Result` apart
  where `step` needs it: `Err(IllegalMove(reason))` yields the refusal text,
  and `Ok(1)` picks the winner's message, so no helper effect is needed. A
  tuple still cannot be opened in a function, so the turn tuple goes to the
  host unopened. The board lives in the host behind the `Board`
  effect, and a typed move comes back one field at a time (`Input.FromRow`,
  `FromCol`, `ToRow`, `ToCol`) after `Input.Read` returns the command code.
- **Grouped clauses.** Read-only replies (`Winner`, `Turn`) sit in groups
  that share a state head and its `as s` alias, so each reply returns `s`
  unchanged. The `Resign` clause stays paired because one alternative
  pattern covers both live states.
- **No string operations.** Telos chooses which message to print but
  cannot build strings, so the prompt that names a square (`jump again from
  e5`) is formatted by the host from the turn tuple.
- **No `/` or `%`.** Dark squares are walked by alternating the first column
  (`3 - first`), not by testing parity.
- **Direct calls.** Pure helpers like `owns` and board queries use ordinary
  calls. A query's `requires Board` tells the host what to provide.

## Tests

`test/checkers.test.js` (part of `mise run test`) covers the opening position,
each refusal message, kings, mandatory jumps, and the turn machine: passing
the turn, multi-jumps in `Jumping`, refused moves leaving board and turn
unchanged, moving out of turn, resigning (also mid-jump), `GameOver` after
the end, crowning ending a capture turn, and losing with no moves (also from
the start). Through the real host: input parsing, scripted games (invalid
input, help, a multi-jump to a win, end of input), 400- and 2000-move games
in one run, and a smoke test that pipes input into the CLI.
