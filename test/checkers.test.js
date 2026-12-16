// Checkers: exercise the actual Telos board and game machine, then the CLI.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { UNIT, formatValue, load, none, some } from "telos-js";

const source = readFileSync(new URL("../examples/checkers/checkers.telos", import.meta.url), "utf8");
const program = load(source);
const BLACK = 1n;
const WHITE = -1n;
const opening = "new_board()";

// Fixtures are Telos setup statements, not a second board implementation.
const sq = (name) => [Number(name[1]), "abcdefgh".indexOf(name[0]) + 1];
const boardWith = (pieces) => Object.entries(pieces)
  .map(([name, piece]) => `Board.Put(${sq(name).join(", ")}, ${piece})`).join("\n");

// Inspect the resulting position before leaving the board handler.
async function probe(setup, body, terminal = {}) {
  const fixture = load(`${source}
fn probe() requires Terminal {
    {
        ${setup}
        let answer = { ${body} }
        let axis = [1, 2, 3, 4, 5, 6, 7, 8]
        let rows = List.map(axis, fn(r) { List.map(axis, fn(c) { Board.At(r, c) }) })
        (answer, rows)
    } given board()
}
`);
  const said = [];
  const result = await fixture.run("probe", [], {
    Terminal: { Write: (text) => (said.push(text.trimEnd()), UNIT), ...terminal },
  }).finally(() => fixture.dispose());
  const [value, rows] = result.items;
  const pieces = {};
  rows.forEach((row, r) => row.forEach((piece, c) => {
    if (piece !== 0n) pieces[`${"abcdefgh"[c]}${r + 1}`] = piece;
  }));
  return { value, pieces, said };
}

// Use square names in the test cases as shorthand for Game.Move's four numbers.
async function inGame(board, player, body) {
  const telos = body.replace(/Game\.Move\("([a-h][1-8])", "([a-h][1-8])"\)/g, (_, from, to) =>
    `Game.Move(${[...sq(from), ...sq(to)].join(", ")})`,
  );
  const result = await probe(board, `{ ${telos} } given game(${player})`);
  return { ...result, value: formatValue(result.value) };
}

// Each probe gets a fresh board, so a successful Game.Move cannot leak into the next case.
async function check(board, player, from, to, refusal) {
  const move = `Game.Move(${[...sq(from), ...sq(to)].join(", ")})`;
  const { value } = await inGame(board, player, move);
  assert.equal(value, refusal ? `Err(IllegalMove("${refusal}"))` : "Ok(())", `${from}-${to}`);
}

async function play(lines, { board, start } = {}) {
  const queue = [...lines];
  let out = "";
  let reads = 0;
  const Terminal = {
    ReadLine() {
      reads++;
      return queue.length ? some([...queue.shift()]) : none;
    },
    Write(text) {
      out += text;
      return UNIT;
    },
  };
  const { value: winner, pieces } = board === undefined
    ? { value: await program.run("play", [], { Terminal }) }
    : await probe(board, `play_from(${start})`, Terminal);
  return { winner, pieces, out, reads, unread: queue };
}

// --- opening position ------------------------------------------------------

test("new_board sets up 12 men each on the dark squares", async () => {
  const { pieces: all } = await probe(opening, "()");
  const black = Object.keys(all).filter((k) => all[k] === BLACK);
  const white = Object.keys(all).filter((k) => all[k] === WHITE);
  assert.equal(black.length, 12);
  assert.equal(white.length, 12);
  assert.ok(white.includes("a1") && white.includes("h2") && white.includes("g3"));
  assert.ok(black.includes("b8") && black.includes("a7") && black.includes("h6"));
  for (const name of [...black, ...white]) {
    const [r, c] = sq(name);
    assert.equal((r + c) % 2, 0, `${name} is a dark square`);
  }
});

// --- move legality -----------------------------------------------------------

test("a simple forward step is legal", async () => {
  await check(boardWith({ f6: BLACK }), BLACK, "f6", "e5");
  await check(boardWith({ c3: WHITE }), WHITE, "c3", "d4");
});

test("illegal moves are rejected with a reason", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE, d4: WHITE, c3: WHITE });
  await check(board, BLACK, "a1", "b2", "You have no piece on that square.");
  await check(board, BLACK, "e5", "f4", "You have no piece on that square.");
  await check(board, BLACK, "f6", "f5", "Move diagonally: one square, or two to jump.");
  await check(board, BLACK, "f6", "c3", "Move diagonally: one square, or two to jump.");
  await check(board, BLACK, "f6", "g7", "Only kings move backward.");
  await check(board, WHITE, "d4", "e5", "That square is occupied.");
  await check(board, WHITE, "c3", "a5", "You can only jump over an opponent's piece.");
  await check(board, BLACK, "f6", "g9", "That square is off the board.");
});

test("kings move and jump backward", async () => {
  const board = boardWith({ d4: 2n, e5: WHITE });
  await check(board, BLACK, "d4", "c5", "A jump is available, and jumping is mandatory.");
  await check(board, BLACK, "d4", "f6");
  await check(boardWith({ d4: 2n }), BLACK, "d4", "c5");
});

test("jumps are mandatory, but any available jump may be chosen", async () => {
  const board = boardWith({ f6: BLACK, b6: BLACK, a5: BLACK, e5: WHITE, c5: WHITE });
  await check(board, BLACK, "a5", "b4", "A jump is available, and jumping is mandatory.");
  await check(board, BLACK, "f6", "d4");
  await check(board, BLACK, "b6", "d4");
});

// --- the game machine: applying moves and whose turn it is -------------------

test("Black moves first; Turn is (player, forced row, forced col)", async () => {
  const board = opening;
  const { value } = await inGame(board, BLACK, `(Game.Turn, Game.Winner, Game.Move("f6", "e5"), Game.Turn)`);
  assert.equal(value, "((1, 0, 0), Err(InProgress), Ok(()), (-1, 0, 0))");
});

test("a jump removes the jumped piece and passes the turn when no jump follows", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE, a1: WHITE });
  const { value, pieces } = await inGame(board, BLACK, `(Game.Move("f6", "d4"), Game.Turn)`);
  assert.equal(value, "(Ok(()), (-1, 0, 0))");
  assert.deepEqual(pieces, { d4: BLACK, a1: WHITE });
});

test("a multi-jump keeps the same player on the jumping piece (Jumping state)", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, a5: BLACK, h2: WHITE });
  const { value, pieces } = await inGame(board, BLACK, `
        let first = Game.Move("c7", "e5")
        let turn = Game.Turn
        let other = Game.Move("a5", "b4")
        let step = Game.Move("e5", "f4")
        let second = Game.Move("e5", "c3")
        let white = Game.Move("h2", "g3")
        (first, turn, other, step, second, white, Game.Turn)`);
  assert.equal(
    value,
    "(Ok(()), (1, 5, 5), " +
      'Err(IllegalMove("You must keep jumping with the piece that just jumped.")), ' +
      'Err(IllegalMove("You must jump again with this piece.")), ' +
      "Ok(()), Ok(()), (1, 0, 0))",
  );
  assert.deepEqual(pieces, { c3: BLACK, a5: BLACK, g3: WHITE });
});

test("during a multi-jump, bounds precede the forced piece and path checks precede step refusal", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE });
  const { value, pieces } = await inGame(board, BLACK, `
        let first = Game.Move("c7", "e5")
        let off = Game.Move(7, 3, 9, 5)
        let wrong = Game.Move("c7", "d6")
        let occupied = Game.Move("e5", "d4")
        (first, off, wrong, occupied, Game.Turn)`);
  assert.equal(value,
    '(Ok(()), Err(IllegalMove("That square is off the board.")), ' +
    'Err(IllegalMove("You must keep jumping with the piece that just jumped.")), ' +
    'Err(IllegalMove("That square is occupied.")), (1, 5, 5))');
  assert.deepEqual(pieces, { e5: BLACK, d4: WHITE });
});

test("an illegal move changes neither the board nor whose turn it is", async () => {
  const board = opening;
  const { pieces: before } = await probe(opening, "()");
  const { value, pieces } = await inGame(board, BLACK, `
        let wrong_side = Game.Move("c3", "d4")
        let sideways = Game.Move("f6", "f5")
        let backward = Game.Move("f6", "g7")
        (wrong_side, sideways, backward, Game.Turn)`);
  assert.equal(
    value,
    '(Err(IllegalMove("You have no piece on that square.")), ' +
      'Err(IllegalMove("Move diagonally: one square, or two to jump.")), ' +
      'Err(IllegalMove("Only kings move backward.")), (1, 0, 0))',
  );
  assert.deepEqual(pieces, before);
});

test("the opening of a short game: forced jump, out of turn, resignation, game over", async () => {
  // d6-c5, e3-d4, c5xe3. White must now jump, so a3-b4 is refused and White
  // is still to move; Black cannot move out of turn. White resigns instead.
  const board = opening;
  const { value, pieces } = await inGame(board, BLACK, `
        let first = Game.Move("d6", "c5")
        let reply = Game.Move("e3", "d4")
        let jump = Game.Move("c5", "e3")
        let refused = Game.Move("a3", "b4")
        let out_of_turn = Game.Move("b6", "a5")
        let before = Game.Winner
        Game.Resign
        let again = Game.Resign
        (first, reply, jump, refused, out_of_turn, before, Game.Winner, Game.Move("d2", "f4"), Game.Turn, again)`);
  assert.equal(
    value,
    "(Ok(()), Ok(()), Ok(()), " +
      'Err(IllegalMove("A jump is available, and jumping is mandatory.")), ' +
      'Err(IllegalMove("You have no piece on that square.")), Err(InProgress), Ok(1), Err(GameOver), (0, 0, 0), ())',
  );
  assert.equal(pieces.e3, BLACK);
  assert.equal(pieces.d4, undefined);
  assert.equal(pieces.a3, WHITE);
  assert.equal(pieces.b4, undefined);
  assert.equal(pieces.b6, BLACK);
  assert.equal(pieces.f4, undefined, "a move after the game is over writes nothing");
});

test("resigning while Jumping ends the game for the jumping player", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, h2: WHITE });
  const { value } = await inGame(board, BLACK, `
        let first = Game.Move("c7", "e5")
        let turn = Game.Turn
        Game.Resign
        (first, turn, Game.Winner)`);
  assert.equal(value, "(Ok(()), (1, 5, 5), Ok(-1))");
});

test("reaching the far row crowns the man and ends the turn, even mid-capture", async () => {
  // Black c3xe1 crowns; as a king it could jump f2 next, but the turn ends.
  const board = boardWith({ c3: BLACK, d2: WHITE, f2: WHITE });
  const { value, said, pieces } = await inGame(board, BLACK, `(Game.Move("c3", "e1"), Game.Turn)`);
  assert.equal(value, "(Ok(()), (-1, 0, 0))");
  assert.equal(pieces.e1, 2n);
  assert.deepEqual(said, ["Crowned! That piece is now a king."]);
  // A White man crowns on row 8.
  const w = boardWith({ c7: WHITE, h6: BLACK });
  const white = await inGame(w, WHITE, `(Game.Move("c7", "b8"), Game.Turn)`);
  assert.equal(white.value, "(Ok(()), (1, 0, 0))");
  assert.equal(white.pieces.b8, -2n);
});

test("a player with no legal moves loses", async () => {
  // Capturing White's last piece ends the game.
  const last = await inGame(boardWith({ f6: BLACK, e5: WHITE }), BLACK,
    `(Game.Move("f6", "d4"), Game.Winner, Game.Move("d4", "c3"))`);
  assert.equal(last.value, "(Ok(()), Ok(1), Err(GameOver))");
  // White's only man is blocked from the start: d2 -> c3 and e3 are occupied, no jumps land.
  const board = boardWith({ d2: WHITE, c3: BLACK, e3: BLACK, b4: BLACK, f4: BLACK });
  assert.equal((await inGame(board, WHITE, "(Game.Winner, Game.Turn)")).value, "(Ok(1), (0, 0, 0))");
  const { out, winner, reads } = await play(["c3-d4"], { board, start: WHITE });
  assert.match(out, /White has no legal moves\. Black wins!\n$/);
  assert.equal(formatValue(winner), "Ok(1)");
  assert.equal(reads, 0);
});

// --- Telos command parser and terminal boundary --------------------------------

test("play requires only terminal I/O", () => {
  assert.deepEqual(program.signature("play").requirements, ["Terminal"]);
});

test("the game parses commands and square syntax, not legality", () => {
  const parse = (line) => formatValue(program.call("parse", [...line]));
  assert.equal(parse("f6-e5"), "Move(6, 6, 5, 5)");
  assert.equal(parse("  C3 D4 "), "Move(3, 3, 4, 4)");
  assert.equal(parse("e5xc3"), "Move(5, 5, 3, 3)");
  assert.equal(parse("a1h8"), "Move(1, 1, 8, 8)");
  assert.equal(parse(" h8\t X  F6\t"), "Move(8, 8, 6, 6)");
  for (const line of ["?", "H", " h ", "HeLp"]) assert.equal(parse(line), "Help");
  for (const line of ["q", " Q ", "qUiT"]) assert.equal(parse(line), "Quit");
  for (const bad of ["", " ", "i1-a2", "a9-b8", "f6", "f6-e5-d4", "hello", "h 8g7",
    "h8--g7", "h8 x x g7", "h8-g 7", "qu it", "q!", "he", "help me", "a1b2!"]) {
    assert.equal(parse(bad), "Unreadable", bad);
  }
});

// --- whole games through Terminal --------------------------------------------

test("scripted play: invalid input is refused and the same player asked again", async () => {
  const { out, unread } = await play(["f6-e5", "nonsense", "c3-c4", "f6-e5", "c3-d4", "g7-f6", "q"]);
  assert.deepEqual(unread, []);
  assert.match(out, /Could not read that/);
  assert.match(out, /Move diagonally: one square, or two to jump\./);
  assert.match(out, /You have no piece on that square\./);
  // The refused attempts did not change whose turn it was.
  assert.match(out, /A jump is available, and jumping is mandatory\.\nBlack to move/);
  assert.match(out, /Black quits\. White wins\.\n$/);
  assert.match(out, /7  b   b   b   b    7\n6    b   b   \.   b  6\n5  \.   \.   b   \.    5\n4    \.   w   \.   \.  4/);
});

test("scripted play: a multi-jump ends the game when the last piece falls", async () => {
  const { out, pieces, unread } = await play(["c7-e5", "a5-b4", "e5-c3", "q"], {
    board: boardWith({ c7: BLACK, a5: BLACK, d6: WHITE, d4: WHITE }),
    start: BLACK,
  });
  assert.match(out, /Black, jump again from e5: You must keep jumping/);
  assert.match(out, /White has no legal moves\. Black wins!\n$/);
  assert.deepEqual(unread, ["q"]);
  assert.deepEqual(pieces, { a5: BLACK, c3: BLACK });
});

test("end of input quits cleanly", async () => {
  const { out, winner } = await play([]);
  assert.match(out, /Black to move .*\nBlack quits\. White wins\.\n$/);
  assert.equal(formatValue(winner), "Ok(-1)");
});

test("help, and resigning mid-jump through the host", async () => {
  const { out, winner } = await play(["?", "c7-e5", "q"], {
    board: boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, h2: WHITE }),
    start: BLACK,
  });
  assert.match(out, /Jumping is mandatory\./);
  assert.match(out, /Black, jump again from e5: Black quits\. White wins\.\n$/);
  assert.equal(formatValue(winner), "Ok(-1)");
});

// The whole game is one Telos run with the machine installed once.
for (const rounds of [100, 500]) {
  test(`a long game does not grow the stack: ${rounds * 4} king moves in one run`, async () => {
    const lines = [];
    for (let i = 0; i < rounds; i++) lines.push("a1-b2", "h8-g7", "b2-a1", "g7-h8");
    lines.push("q");
    const { reads, out, unread, pieces } = await play(lines, { board: boardWith({ a1: 2n, h8: -2n }), start: BLACK });
    assert.equal(reads, rounds * 4 + 1);
    assert.deepEqual(unread, []);
    assert.doesNotMatch(out, /must|cannot|Could not/);
    assert.match(out, /Black quits\. White wins\.\n$/);
    assert.equal(out.match(/\n   a b c d e f g h\n8/g).length, rounds * 4 + 1);
    assert.deepEqual(pieces, { a1: 2n, h8: -2n });
  });
}

test("render draws dark squares only, row 8 at the top", async () => {
  const { value: text } = await probe(boardWith({ b8: BLACK, a1: -2n }), "render()");
  const lines = text.split("\n");
  assert.equal(lines[1], "8    b   .   .   .  8");
  assert.equal(lines[8], "1  W   .   .   .    1");
});

// --- the real CLI ------------------------------------------------------------------

function cli(input) {
  const script = fileURLToPath(new URL("../examples/checkers/checkers.js", import.meta.url));
  const r = spawnSync(process.execPath, [script], {
    input,
    encoding: "utf8",
    timeout: 20000,
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stderr, "");
  return r.stdout;
}

test("CLI: help, invalid input, moves, capture and quit over piped lines", () => {
  const out = cli("?\n\nF6-e5\nc3-c5\nc3 d4\ne5xc3\nquit\n");
  assert.match(out, /^Checkers: Black moves first\./);
  assert.match(out, /Jumping is mandatory\./);
  assert.match(out, /Could not read that/);
  assert.match(out, /Move diagonally/);
  assert.match(out, /5  \.   \.   b   \.    5\n4    \.   w   \.   \.  4/);
  assert.match(out, /5  \.   \.   \.   \.    5\n4    \.   \.   \.   \.  4\n3  w   b   w   w    3/);
  assert.match(out, /White to move .*White quits\. Black wins\.\n$/);
});

test("CLI: a final unterminated move is played before EOF", () => {
  assert.match(cli("f6e5"), /White to move .*\nWhite quits\. Black wins\.\n$/);
});
