// Host for checkers.telos: a two-player terminal game, no dependencies.
//   node examples/checkers/checkers.js
//
// The Telos script decides everything about the game. This host provides the
// three effects the script leaves open (Board, Screen, Input) and repeats
// `run turn(state)` until the script reports that the game is over.
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";
import { load, UNIT } from "../../src/index.js";

export const source = readFileSync(new URL("./checkers.telos", import.meta.url), "utf8");

export const COMMAND = { move: 0n, quit: 1n, help: 2n, unreadable: 3n };

const FILES = "abcdefgh";
const SYMBOL = { "0": ".", "1": "b", "2": "B", "-1": "w", "-2": "W" };

// An 8x8 board indexed [row 1..8][col 1..8]; pieces are Telos Ints (BigInt).
export function createBoard() {
  const cells = Array.from({ length: 9 }, () => Array(9).fill(0n));
  const check = (row, col) => {
    if (row < 1n || row > 8n || col < 1n || col > 8n) throw new RangeError(`square ${row},${col} is off the board`);
  };
  return {
    cells,
    at(row, col) {
      check(row, col);
      return cells[Number(row)][Number(col)];
    },
    put(row, col, piece) {
      check(row, col);
      cells[Number(row)][Number(col)] = piece;
    },
  };
}

export function squareName(row, col) {
  return `${FILES[Number(col) - 1]}${row}`;
}

export function render(board) {
  const lines = ["   a b c d e f g h"];
  for (let row = 8; row >= 1; row--) {
    const cells = [];
    for (let col = 1; col <= 8; col++) {
      // Light squares are never used; leave them blank.
      cells.push((row + col) % 2 === 0 ? SYMBOL[String(board.cells[row][col])] : " ");
    }
    lines.push(`${row}  ${cells.join(" ")}  ${row}`);
  }
  lines.push("   a b c d e f g h");
  return lines.join("\n");
}

// Syntax only: which command was typed, and which squares. Legality is the
// script's business.
export function parseCommand(line) {
  const text = line.trim().toLowerCase();
  if (text === "q" || text === "quit") return { command: COMMAND.quit };
  if (text === "?" || text === "h" || text === "help") return { command: COMMAND.help };
  const m = /^([a-h])([1-8])\s*(?:-|x|\s)?\s*([a-h])([1-8])$/.exec(text);
  if (!m) return { command: COMMAND.unreadable };
  const col = (f) => BigInt(FILES.indexOf(f) + 1);
  return {
    command: COMMAND.move,
    move: { fromRow: BigInt(m[2]), fromCol: col(m[1]), toRow: BigInt(m[4]), toCol: col(m[3]) },
  };
}

export function prompt(player, forcedRow, forcedCol) {
  const name = player === 1n ? "Black" : "White";
  if (forcedRow > 0n) return `${name}, jump again from ${squareName(forcedRow, forcedCol)}: `;
  return `${name} to move (e.g. ${player === 1n ? "f6-e5" : "c3-d4"}; ? help, q quit): `;
}

// Effect handlers for program.run. `readLine` returns the next line, or null
// at end of input (treated as quit).
export function makeHandlers({ board, readLine, write }) {
  let last = null;
  const field = (name) => () => {
    if (!last) throw new Error(`Input.${name} asked before a move was read`);
    return last[name];
  };
  return {
    Board: {
      At: (row, col) => board.at(row, col),
      Put: (row, col, piece) => (board.put(row, col, piece), UNIT),
    },
    Screen: {
      Show: () => (write(`\n${render(board)}\n`), UNIT),
      Say: (text) => (write(`${text}\n`), UNIT),
    },
    Input: {
      Read: async (player, forcedRow, forcedCol) => {
        write(prompt(player, forcedRow, forcedCol));
        const line = await readLine();
        if (line === null) {
          write("\n");
          return COMMAND.quit;
        }
        const parsed = parseCommand(line);
        last = parsed.move ?? null;
        return parsed.command;
      },
      FromRow: field("fromRow"),
      FromCol: field("fromCol"),
      ToRow: field("toRow"),
      ToCol: field("toCol"),
    },
  };
}

// Play one game. The loop here is a trampoline: each `turn` run is short and
// returns the next state, so a long game never deepens the JS stack.
// `start` (a state tuple's items) skips the opening setup; tests use it with
// a prepared board.
export async function playCheckers({ readLine, write, program = load(source), board = createBoard(), start = null }) {
  const handlers = makeHandlers({ board, readLine, write });
  let state = start
    ? { items: [true, ...start] }
    : await program.run("new_game", [], { Board: handlers.Board, Screen: handlers.Screen });
  let steps = 0;
  while (state.items[0] === true) {
    state = await program.run("turn", state.items.slice(1), handlers);
    steps++;
  }
  return { board, steps, finalState: state };
}

// Lines from a stream, one at a time; null at end of input.
export function lineReader(input) {
  const rl = createInterface({ input, terminal: false });
  const iterator = rl[Symbol.asyncIterator]();
  return {
    readLine: async () => {
      const { value, done } = await iterator.next();
      return done ? null : value;
    },
    close: () => rl.close(),
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { readLine, close } = lineReader(process.stdin);
  try {
    await playCheckers({ readLine, write: (text) => process.stdout.write(text) });
  } finally {
    close();
  }
}
