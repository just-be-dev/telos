// Checkers example: rules and the turn machine in
// examples/checkers/checkers.telos, the host in examples/checkers/checkers.js.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { UNIT, formatValue } from "../src/wasm/index.ts";
import { load } from "../src/wasm/node.ts";
import {
  source, createBoard, makeHandlers, parseCommand, playCheckers, render, COMMAND,
} from "../examples/checkers/checkers.js";

const program = load(source);
const BLACK = 1n;
const WHITE = -1n;

// "c7" -> [7n, 3n]
const sq = (name) => [BigInt(name[1]), BigInt("abcdefgh".indexOf(name[0]) + 1)];

// A board holding only the given pieces, e.g. { c7: 1n, d6: -1n }.
function boardWith(pieces) {
  const board = createBoard();
  for (const [name, piece] of Object.entries(pieces)) board.put(...sq(name), piece);
  return board;
}

function pieces(board) {
  const found = {};
  for (let row = 1; row <= 8; row++) {
    for (let col = 1; col <= 8; col++) {
      const p = board.cells[row][col];
      if (p !== 0n) found[`${"abcdefgh"[col - 1]}${row}`] = p;
    }
  }
  return found;
}

// Run one rules workflow against a board, recording what the script says.
async function rules(board, name, args) {
  const said = [];
  const { reads: _, ...handlers } = makeHandlers({ board, readLine: async () => null, write: () => {} });
  handlers.Screen.Say = (text) => (said.push(text), UNIT);
  const value = await program.run(name, args, handlers);
  return { value, said };
}

// Run Telos statements against one installation of the game machine, with
// \`player\` to move first; \`Game.Move("f6", "e5")\` is shorthand for the four
// numbers. Returns the block's value in Telos syntax and what was said.
async function inGame(board, player, body) {
  const telos = body.replace(/Game\.Move\("([a-h][1-8])", "([a-h][1-8])"\)/g, (_, from, to) =>
    `Game.Move(${[...sq(from), ...sq(to)].join(", ")})`,
  );
  const probe = load(`${source}
fn probe(first: Int) requires Board | Screen {
    {
${telos}
    } given game(first)
}
`);
  const said = [];
  const { reads: _, ...handlers } = makeHandlers({ board, readLine: async () => null, write: () => {} });
  handlers.Screen.Say = (text) => (said.push(text), UNIT);
  const value = await probe.run("probe", [player], { Board: handlers.Board, Screen: handlers.Screen });
  return { value: formatValue(value), said };
}

// A successful Game.Move writes to the board. Probe each candidate on a fresh copy.
async function check(board, player, from, to, refusal) {
  const move = `Game.Move(${[...sq(from), ...sq(to)].join(", ")})`;
  const { value } = await inGame(boardWith(pieces(board)), player, move);
  assert.equal(value, refusal ? `Err(IllegalMove("${refusal}"))` : "Ok(())", `${from}-${to}`);
}

// Feed scripted lines to the real host loop and collect everything printed.
async function play(lines, options = {}) {
  const queue = [...lines];
  let out = "";
  const result = await playCheckers({
    readLine: async () => (queue.length ? queue.shift() : null),
    write: (text) => {
      out += text;
    },
    ...options,
  });
  return { ...result, out, unread: queue };
}

// --- opening position ------------------------------------------------------

test("new_board sets up 12 men each on the dark squares", async () => {
  const board = createBoard();
  await rules(board, "new_board", []);
  const all = pieces(board);
  const black = Object.keys(all).filter((k) => all[k] === BLACK);
  const white = Object.keys(all).filter((k) => all[k] === WHITE);
  assert.equal(black.length, 12);
  assert.equal(white.length, 12);
  assert.ok(white.includes("a1") && white.includes("h2") && white.includes("g3"));
  assert.ok(black.includes("b8") && black.includes("a7") && black.includes("h6"));
  for (const name of [...black, ...white]) {
    const [r, c] = sq(name);
    assert.equal((r + c) % 2n, 0n, `${name} is a dark square`);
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
  const board = createBoard();
  await rules(board, "new_board", []);
  const { value } = await inGame(board, BLACK, `(Game.Turn, Game.Winner, Game.Move("f6", "e5"), Game.Turn)`);
  assert.equal(value, "((1, 0, 0), Err(InProgress), Ok(()), (-1, 0, 0))");
});

test("a jump removes the jumped piece and passes the turn when no jump follows", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE, a1: WHITE });
  const { value } = await inGame(board, BLACK, `(Game.Move("f6", "d4"), Game.Turn)`);
  assert.equal(value, "(Ok(()), (-1, 0, 0))");
  assert.deepEqual(pieces(board), { d4: BLACK, a1: WHITE });
});

test("a multi-jump keeps the same player on the jumping piece (Jumping state)", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, a5: BLACK, h2: WHITE });
  const { value } = await inGame(board, BLACK, `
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
  assert.deepEqual(pieces(board), { c3: BLACK, a5: BLACK, g3: WHITE });
});

test("during a multi-jump, bounds precede the forced piece and path checks precede step refusal", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE });
  const { value } = await inGame(board, BLACK, `
        let first = Game.Move("c7", "e5")
        let off = Game.Move(7, 3, 9, 5)
        let wrong = Game.Move("c7", "d6")
        let occupied = Game.Move("e5", "d4")
        (first, off, wrong, occupied, Game.Turn)`);
  assert.equal(value,
    '(Ok(()), Err(IllegalMove("That square is off the board.")), ' +
    'Err(IllegalMove("You must keep jumping with the piece that just jumped.")), ' +
    'Err(IllegalMove("That square is occupied.")), (1, 5, 5))');
  assert.deepEqual(pieces(board), { e5: BLACK, d4: WHITE });
});

test("an illegal move changes neither the board nor whose turn it is", async () => {
  const board = createBoard();
  await rules(board, "new_board", []);
  const before = pieces(board);
  const { value } = await inGame(board, BLACK, `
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
  assert.deepEqual(pieces(board), before);
});

test("the opening of a short game: forced jump, out of turn, resignation, game over", async () => {
  // d6-c5, e3-d4, c5xe3. White must now jump, so a3-b4 is refused and White
  // is still to move; Black cannot move out of turn. White resigns instead.
  const board = createBoard();
  await rules(board, "new_board", []);
  const { value } = await inGame(board, BLACK, `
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
  const p = pieces(board);
  assert.equal(p.e3, BLACK);
  assert.equal(p.d4, undefined);
  assert.equal(p.a3, WHITE);
  assert.equal(p.b4, undefined);
  assert.equal(p.b6, BLACK);
  assert.equal(p.f4, undefined, "a move after the game is over writes nothing");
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
  const { value, said } = await inGame(board, BLACK, `(Game.Move("c3", "e1"), Game.Turn)`);
  assert.equal(value, "(Ok(()), (-1, 0, 0))");
  assert.equal(board.at(...sq("e1")), 2n);
  assert.deepEqual(said, ["Crowned! That piece is now a king."]);
  // A White man crowns on row 8.
  const w = boardWith({ c7: WHITE, h6: BLACK });
  const white = await inGame(w, WHITE, `(Game.Move("c7", "b8"), Game.Turn)`);
  assert.equal(white.value, "(Ok(()), (1, 0, 0))");
  assert.equal(w.at(...sq("b8")), -2n);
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

// --- host parsing --------------------------------------------------------------

test("the host parses squares and commands, not legality", () => {
  const move = (fromRow, fromCol, toRow, toCol) => ({ command: COMMAND.move, move: { fromRow, fromCol, toRow, toCol } });
  assert.deepEqual(parseCommand("f6-e5"), move(6n, 6n, 5n, 5n));
  assert.deepEqual(parseCommand("  C3 D4 "), move(3n, 3n, 4n, 4n));
  assert.deepEqual(parseCommand("e5xc3"), move(5n, 5n, 3n, 3n));
  assert.deepEqual(parseCommand("a1h8"), move(1n, 1n, 8n, 8n));
  assert.deepEqual(parseCommand("q"), { command: COMMAND.quit });
  assert.deepEqual(parseCommand("?"), { command: COMMAND.help });
  for (const bad of ["", "i1-a2", "a9-b8", "f6", "f6-e5-d4", "hello"]) {
    assert.deepEqual(parseCommand(bad), { command: COMMAND.unreadable }, bad);
  }
});

// --- whole game through the host loop --------------------------------------------

test("scripted play: invalid input is refused and the same player asked again", async () => {
  const { out, board, unread } = await play(["f6-e5", "nonsense", "c3-c4", "f6-e5", "c3-d4", "g7-f6", "q"]);
  assert.deepEqual(unread, []);
  assert.match(out, /Could not read that/);
  assert.match(out, /Move diagonally: one square, or two to jump\./);
  assert.match(out, /You have no piece on that square\./);
  // The refused attempts did not change whose turn it was.
  assert.match(out, /A jump is available, and jumping is mandatory\.\nBlack to move/);
  assert.match(out, /Black quits\. White wins\.\n$/);
  assert.equal(board.at(...sq("e5")), BLACK);
  assert.equal(board.at(...sq("d4")), WHITE);
  assert.equal(board.at(...sq("g7")), BLACK);
});

test("scripted play: a multi-jump ends the game when the last piece falls", async () => {
  const { out, board } = await play(["c7-e5", "a5-b4", "e5-c3", "q"], {
    board: boardWith({ c7: BLACK, a5: BLACK, d6: WHITE, d4: WHITE }),
    start: BLACK,
  });
  assert.match(out, /Black, jump again from e5: You must keep jumping/);
  assert.match(out, /White has no legal moves\. Black wins!\n$/);
  assert.deepEqual(pieces(board), { a5: BLACK, c3: BLACK });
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

// The whole game is one Telos run with the machine installed once. The
// doubling loop nests about 2 * log2(n) deep.
for (const rounds of [100, 500]) {
  test(`a long game does not grow the stack: ${rounds * 4} king moves in one run`, async () => {
    const lines = [];
    for (let i = 0; i < rounds; i++) lines.push("a1-b2", "h8-g7", "b2-a1", "g7-h8");
    lines.push("q");
    const { reads, out, unread, board } = await play(lines, { board: boardWith({ a1: 2n, h8: -2n }), start: BLACK });
    assert.equal(reads, rounds * 4 + 1);
    assert.deepEqual(unread, []);
    assert.doesNotMatch(out, /must|cannot|Could not/);
    assert.match(out, /Black quits\. White wins\.\n$/);
    assert.deepEqual(pieces(board), { a1: 2n, h8: -2n });
  });
}

test("render draws dark squares only, row 8 at the top", () => {
  const text = render(boardWith({ b8: BLACK, a1: -2n }));
  const lines = text.split("\n");
  assert.equal(lines[1], "8    b   .   .   .  8");
  assert.equal(lines[8], "1  W   .   .   .    1");
});

// --- the real CLI ------------------------------------------------------------------

test("CLI smoke test: node examples/checkers/checkers.js with piped input", () => {
  const script = fileURLToPath(new URL("../examples/checkers/checkers.js", import.meta.url));
  const r = spawnSync(process.execPath, [script], {
    input: "f6-e5\nc3-c5\nc3-d4\nq\n",
    encoding: "utf8",
    timeout: 20000,
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stderr, "");
  assert.match(r.stdout, /^Checkers: Black moves first\./);
  assert.match(r.stdout, /Move diagonally/);
  assert.match(r.stdout, /Black to move .*Black quits\. White wins\./);
  // Board after f6-e5 and c3-d4.
  assert.match(r.stdout, /5  \.   \.   b   \.    5\n4    \.   w   \.   \.  4/);
});
