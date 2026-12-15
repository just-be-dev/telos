// Checkers example: rules in examples/checkers/checkers.telos and the host
// flow in examples/checkers/checkers.js.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { readFileSync } from "node:fs";
import { load, UNIT, formatValue } from "../src/index.js";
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
  const handlers = makeHandlers({ board, readLine: async () => null, write: () => {} });
  handlers.Screen.Say = (text) => (said.push(text), UNIT);
  const value = await program.run(name, args, handlers);
  return { value, said };
}

const check = (board, player, from, to, forced = [0n, 0n]) =>
  rules(board, "check_move", [player, ...forced, ...sq(from), ...sq(to)]).then((r) => r.value);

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

test("new_game sets up 12 men each on the dark squares; Black moves first", async () => {
  const board = createBoard();
  const { value } = await rules(board, "new_game", []);
  assert.deepEqual(value.items, [true, BLACK, 0n, 0n, true]);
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
  assert.equal(await check(boardWith({ f6: BLACK }), BLACK, "f6", "e5"), "");
  assert.equal(await check(boardWith({ c3: WHITE }), WHITE, "c3", "d4"), "");
});

test("illegal moves are rejected with a reason", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE, d4: WHITE, c3: WHITE });
  assert.equal(await check(board, BLACK, "a1", "b2"), "You have no piece on that square.");
  assert.equal(await check(board, BLACK, "e5", "f4"), "You have no piece on that square.");
  assert.equal(await check(board, BLACK, "f6", "f5"), "Move diagonally: one square, or two to jump.");
  assert.equal(await check(board, BLACK, "f6", "c3"), "Move diagonally: one square, or two to jump.");
  assert.equal(await check(board, BLACK, "f6", "g7"), "Only kings move backward.");
  assert.equal(await check(board, WHITE, "d4", "e5"), "That square is occupied.");
  assert.equal(await check(board, WHITE, "c3", "a5"), "You can only jump over an opponent's piece.");
  const off = await rules(board, "check_move", [BLACK, 0n, 0n, 6n, 6n, 9n, 7n]);
  assert.equal(off.value, "That square is off the board.");
});

test("kings move and jump backward", async () => {
  const board = boardWith({ d4: 2n, e5: WHITE });
  assert.equal(await check(board, BLACK, "d4", "c5"), "A jump is available, and jumping is mandatory.");
  assert.equal(await check(board, BLACK, "d4", "f6"), "");
  assert.equal(await check(boardWith({ d4: 2n }), BLACK, "d4", "c5"), "");
});

test("jumps are mandatory, but any available jump may be chosen", async () => {
  const board = boardWith({ f6: BLACK, b6: BLACK, a5: BLACK, e5: WHITE, c5: WHITE });
  assert.equal(await check(board, BLACK, "a5", "b4"), "A jump is available, and jumping is mandatory.");
  assert.equal(await check(board, BLACK, "f6", "d4"), "");
  assert.equal(await check(board, BLACK, "b6", "d4"), "");
});

// --- applying moves ----------------------------------------------------------

test("a jump removes the jumped piece and passes the turn when no jump follows", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE });
  const { value } = await rules(board, "make_move", [BLACK, ...sq("f6"), ...sq("d4")]);
  assert.deepEqual(value.items, [true, WHITE, 0n, 0n, true]);
  assert.deepEqual(pieces(board), { d4: BLACK });
});

test("a multi-jump keeps the same player on the jumping piece", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, a5: BLACK });
  const first = await rules(board, "make_move", [BLACK, ...sq("c7"), ...sq("e5")]);
  assert.deepEqual(first.value.items, [true, BLACK, 5n, 5n, true]);
  const forced = [5n, 5n];
  assert.equal(await check(board, BLACK, "a5", "b4", forced), "You must keep jumping with the piece that just jumped.");
  assert.equal(await check(board, BLACK, "e5", "f4", forced), "You must jump again with this piece.");
  assert.equal(await check(board, BLACK, "e5", "c3", forced), "");
  const second = await rules(board, "make_move", [BLACK, ...sq("e5"), ...sq("c3")]);
  assert.deepEqual(second.value.items, [true, WHITE, 0n, 0n, true]);
  assert.deepEqual(pieces(board), { c3: BLACK, a5: BLACK });
});

test("reaching the far row crowns the man and ends the turn, even mid-capture", async () => {
  // Black c3xe1 crowns; as a king it could jump f2 next, but the turn ends.
  const board = boardWith({ c3: BLACK, d2: WHITE, f2: WHITE });
  const { value, said } = await rules(board, "make_move", [BLACK, ...sq("c3"), ...sq("e1")]);
  assert.deepEqual(value.items, [true, WHITE, 0n, 0n, true]);
  assert.equal(board.at(...sq("e1")), 2n);
  assert.deepEqual(said, ["Crowned! That piece is now a king."]);
  // A White man crowns on row 8.
  const w = boardWith({ b7: WHITE });
  await rules(w, "make_move", [WHITE, ...sq("b7"), ...sq("a8")]);
  assert.equal(w.at(...sq("a8")), -2n);
});

test("a player with no legal moves loses", async () => {
  // White's only man is blocked: d2 -> c3 and e3 are occupied, no jumps land.
  const board = boardWith({ d2: WHITE, c3: BLACK, e3: BLACK, b4: BLACK, f4: BLACK });
  const { value, said } = await rules(board, "turn", [WHITE, 0n, 0n, true]);
  assert.deepEqual(value.items, [false, WHITE, 0n, 0n, false]);
  assert.deepEqual(said, ["White has no legal moves. Black wins!"]);
  const empty = await rules(boardWith({ c3: BLACK }), "turn", [WHITE, 0n, 0n, true]);
  assert.deepEqual(empty.said, ["White has no legal moves. Black wins!"]);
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
    start: [BLACK, 0n, 0n, true],
  });
  assert.match(out, /Black, jump again from e5: You must keep jumping/);
  assert.match(out, /White has no legal moves\. Black wins!\n$/);
  assert.deepEqual(pieces(board), { a5: BLACK, c3: BLACK });
});

test("end of input quits cleanly", async () => {
  const { out } = await play([]);
  assert.match(out, /Black to move .*\nBlack quits\. White wins\.\n$/);
});

test("a long game does not grow the stack: 400 king moves in one game", async () => {
  // Two kings shuttle back and forth; each move is a separate `turn` run.
  const lines = [];
  for (let i = 0; i < 100; i++) lines.push("a1-b2", "h8-g7", "b2-a1", "g7-h8");
  lines.push("q");
  const { steps, out } = await play(lines, { board: boardWith({ a1: 2n, h8: -2n }), start: [BLACK, 0n, 0n, true] });
  assert.equal(steps, 401);
  assert.doesNotMatch(out, /must|cannot|Could not/);
});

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

// --- the turn flow as a machine (examples/checkers/turns.telos) --------------

const turns = readFileSync(new URL("../examples/checkers/turns.telos", import.meta.url), "utf8");

async function machineRun(board, name, extra = "") {
  const said = [];
  const handlers = makeHandlers({ board, readLine: async () => null, write: () => {} });
  handlers.Screen.Say = (text) => (said.push(text), UNIT);
  const machineProgram = load(`${source}\n${turns}\n${extra}`);
  const value = await machineProgram.run(name, [], { Board: handlers.Board, Screen: handlers.Screen });
  return { value: formatValue(value), said };
}

test("turns machine: a refused move leaves the board and the turn unchanged", async () => {
  const board = createBoard();
  const { value } = await machineRun(board, "opening");
  assert.equal(
    value,
    "(Ok(()), Ok(()), Ok(()), " +
      'Err(IllegalMove("A jump is available, and jumping is mandatory.")), ' +
      `Err(IllegalMove("You have no piece on that square.")), Err(InProgress), Ok(1), Err(GameOver))`,
  );
  // c5xe3 removed d4; the refused a3-b4 and b6-a5 moved nothing.
  const p = pieces(board);
  assert.equal(p.e3, BLACK);
  assert.equal(p.d4, undefined);
  assert.equal(p.a3, WHITE);
  assert.equal(p.b4, undefined);
  assert.equal(p.b6, BLACK);
});

test("turns machine: a multi-jump keeps the turn on the jumping piece", async () => {
  const board = boardWith({ c7: BLACK, d6: WHITE, d4: WHITE, a5: BLACK, h2: WHITE });
  const extra = `
fn multi() requires Board | Screen {
    {
        let first = Turn.Move(7, 3, 5, 5)
        let other = Turn.Move(5, 1, 4, 2)
        let second = Turn.Move(5, 5, 3, 3)
        let white = Turn.Move(2, 8, 3, 7)
        (first, other, second, white, Turn.Winner)
    } with turns()
}
`;
  const { value } = await machineRun(board, "multi", extra);
  assert.equal(
    value,
    '(Ok(()), Err(IllegalMove("You must keep jumping with the piece that just jumped.")), ' +
      "Ok(()), Ok(()), Err(InProgress))",
  );
  assert.deepEqual(pieces(board), { c3: BLACK, a5: BLACK, g3: WHITE });
});

test("turns machine: capturing the last movable piece ends the game", async () => {
  const board = boardWith({ f6: BLACK, e5: WHITE });
  const extra = `
fn last() requires Board | Screen {
    { (Turn.Move(6, 6, 4, 4), Turn.Winner, Turn.Move(4, 4, 3, 3)) } with turns()
}
`;
  const { value } = await machineRun(board, "last", extra);
  assert.equal(value, "(Ok(()), Ok(1), Err(GameOver))");
});
