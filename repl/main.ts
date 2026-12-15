// The REPL page. All user text reaches the DOM through textContent, never
// innerHTML, and is only ever interpreted by the Telos interpreter in the worker.
import type { Definition, Outcome, ReplError } from "./engine.ts";
import { EXAMPLES, type Example } from "./examples.ts";
import type { FromWorker, ToWorker } from "./protocol.ts";

const byId = <T extends HTMLElement>(id: string, type: new () => T): T => {
  const el = document.getElementById(id);
  if (!(el instanceof type)) throw new Error(`missing #${id}`);
  return el;
};
const $ = (id: string): HTMLElement => byId(id, HTMLElement);
const editor = byId("editor", HTMLTextAreaElement);
const transcript = $("transcript");
const statusEl = $("status");
const runBtn = byId("run", HTMLButtonElement);
const stopBtn = byId("stop", HTMLButtonElement);
const timeoutSel = byId("timeout", HTMLSelectElement);

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: { class?: string; text?: string } = {},
  ...children: Array<Node | string>
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (props.class) el.className = props.class;
  if (props.text !== undefined) el.textContent = props.text;
  for (const c of children) el.append(c);
  return el;
}

// --- worker management ---------------------------------------------------------

let worker: Worker;
let defs: ReadonlyArray<Definition> = [];
let nextId = 1;
let current: { id: number; entry: HTMLElement; input: string; timer: number | null } | null = null;
let queuedStep: { example: Example; index: number } | null = null;

function send(msg: ToWorker): void {
  worker.postMessage(msg);
}

function startWorker(): void {
  worker = new Worker("worker.js", { type: "module" });
  worker.onmessage = (e: MessageEvent<FromWorker>) => onReply(e.data);
  worker.onerror = (e) => {
    e.preventDefault();
    finish(errorOutcome({ kind: "internal", message: `Worker crashed: ${e.message}` }));
    restartWorker();
  };
  send({ type: "restore", defs });
}

function restartWorker(): void {
  worker.terminate();
  startWorker();
}

const errorOutcome = (error: ReplError): Outcome => ({ type: "error", error });

function armTimer(): void {
  if (!current) return;
  if (current.timer !== null) clearTimeout(current.timer);
  const ms = Number(timeoutSel.value);
  current.timer = window.setTimeout(() => {
    abort(`Timed out after ${ms / 1000} s. The interpreter was restarted; definitions are kept.`);
  }, ms);
}

/** Kill a runaway worker, keep the last known definitions, and report. */
function abort(message: string): void {
  if (!current) return;
  finish(errorOutcome({ kind: "runtime", message }));
  restartWorker();
}

// --- transcript ------------------------------------------------------------------

function renderDefs(): void {
  const list = $("defs");
  list.replaceChildren();
  for (const d of defs) {
    const b = h("button", {}, h("span", { class: "kind", text: d.kind }), d.name);
    b.type = "button";
    b.title = "Load this definition into the editor";
    b.addEventListener("click", () => setEditor(d.source));
    list.append(h("li", {}, b));
  }
  $("defs-empty").hidden = defs.length > 0;
}

function addEntry(input: string): HTMLElement {
  welcome?.remove();
  const reuse = h("button", { class: "reuse", text: "edit again" });
  reuse.type = "button";
  reuse.addEventListener("click", () => setEditor(input));
  const entry = h(
    "div",
    { class: "entry" },
    h(
      "div",
      { class: "in" },
      h("span", { class: "prompt", text: "›" }),
      h("pre", { text: input }),
      reuse,
    ),
    h("div", { class: "out running", text: "running…" }),
  );
  transcript.append(entry);
  scrollDown();
  return entry;
}

function scrollDown(): void {
  transcript.scrollTop = transcript.scrollHeight;
}

function setOut(entry: HTMLElement, out: HTMLElement): void {
  entry.querySelector(".out")?.replaceWith(out);
  scrollDown();
}

function renderError(input: string, error: ReplError): HTMLElement {
  const out = h(
    "div",
    { class: "out error" },
    h("div", { class: "msg", text: `${error.kind} error: ${error.message}` }),
  );
  if (error.line !== undefined) {
    const where = error.inDefinition
      ? `in the definition of ${error.inDefinition}, line ${error.line}, column ${error.col}`
      : `line ${error.line}, column ${error.col}`;
    out.append(h("div", { class: "where", text: where }));
    const src = error.inDefinition
      ? defs.find((d) => d.name === error.inDefinition)?.source
      : input;
    const text = src?.split("\n")[error.line - 1];
    if (text !== undefined && error.col !== undefined) {
      const col = Math.min(Math.max(error.col - 1, 0), text.length);
      out.append(
        h(
          "pre",
          { class: "excerpt" },
          text.slice(0, col),
          h("b", { text: text.slice(col, col + 1) || "⏎" }),
          text.slice(col + 1),
        ),
      );
    }
  }
  if (error.hint) out.append(h("div", { class: "hint", text: error.hint }));
  return out;
}

function renderOutcome(input: string, outcome: Outcome): HTMLElement | null {
  switch (outcome.type) {
    case "empty":
      return h("div", { class: "out defined", text: "Nothing to run." });
    case "defined":
      return h(
        "div",
        { class: "out defined" },
        "defined ",
        h("b", { text: outcome.names.join(", ") }),
      );
    case "value":
      return h("div", { class: "out value" }, h("pre", { text: outcome.text }));
    case "cancelled":
      return h("div", {
        class: "out defined",
        text: "Cancelled: the effect operation was not answered.",
      });
    case "error":
      return renderError(input, outcome.error);
    case "request":
      return null;
  }
}

function renderAsk(
  entry: HTMLElement,
  id: number,
  req: Extract<Outcome, { type: "request" }>,
): void {
  const call = `${req.effect}.${req.op}${req.args.length ? `(${req.args.join(", ")})` : ""}`;
  const input = h("input");
  input.type = "text";
  input.placeholder = 'e.g. true, 42, "text", (1, 2), Ok(1)';
  input.setAttribute("aria-label", `Answer for ${call}`);
  input.autocomplete = "off";
  input.spellcheck = false;
  const error = h("div", { class: "err" });
  const answer = h("button", { class: "primary", text: "Answer" });
  const cancel = h("button", { text: "Cancel" });
  cancel.type = "button";
  const form = h("form", {}, input, answer, cancel);
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    error.textContent = "";
    armTimer();
    send({ type: "answer", id, text: input.value });
  });
  cancel.addEventListener("click", () => send({ type: "cancel", id }));
  const box = h(
    "div",
    { class: "out ask" },
    h(
      "div",
      {},
      "No handler for ",
      h("span", { class: "request", text: call }),
      ". The host (you) must answer:",
    ),
    form,
    error,
  );
  askError = error;
  setOut(entry, box);
  input.focus();
}
let askError: HTMLElement | null = null;

// --- running -------------------------------------------------------------------------

function setBusy(busy: boolean): void {
  runBtn.disabled = busy;
  stopBtn.disabled = !busy;
  statusEl.textContent = busy ? "running…" : "";
}

function submit(): void {
  if (current) return;
  const input = editor.value;
  if (input.trim() === "") return;
  history.push(input);
  historyPos = history.length;
  const id = nextId++;
  current = { id, entry: addEntry(input), input, timer: null };
  setBusy(true);
  armTimer();
  send({ type: "submit", id, input });
}

function onReply(reply: FromWorker): void {
  if (!current || reply.id !== current.id) return;
  defs = reply.defs;
  renderDefs();
  const { outcome } = reply;
  if (outcome.type === "request") {
    if (current.timer !== null) clearTimeout(current.timer); // waiting on the user is not "hanging"
    current.timer = null;
    renderAsk(current.entry, reply.id, outcome);
    statusEl.textContent = "waiting for your answer…";
    return;
  }
  if (outcome.type === "error" && reply.pending && askError) {
    // A malformed answer: keep the prompt open.
    if (current.timer !== null) clearTimeout(current.timer);
    current.timer = null;
    askError.textContent = outcome.error.message;
    return;
  }
  finish(outcome);
}

function finish(outcome: Outcome): void {
  if (!current) return;
  const { entry, input, timer } = current;
  if (timer !== null) clearTimeout(timer);
  current = null;
  askError = null;
  const out = renderOutcome(input, outcome);
  if (out) setOut(entry, out);
  setBusy(false);
  if (outcome.type !== "error" || queuedStep?.example.expectsErrors) {
    editor.value = "";
    advanceExample();
  }
  autosize();
  editor.focus();
}

stopBtn.addEventListener("click", () =>
  abort("Stopped. The interpreter was restarted; definitions are kept."),
);

$("reset").addEventListener("click", () => {
  if (current) finish(errorOutcome({ kind: "runtime", message: "Stopped by reset." }));
  defs = [];
  queuedStep = null;
  restartWorker();
  send({ type: "reset" });
  renderDefs();
  transcript.append(
    h("div", { class: "divider", text: "— session reset: all definitions forgotten —" }),
  );
  scrollDown();
  statusEl.textContent = "Session reset.";
  editor.focus();
});

$("clear").addEventListener("click", () => {
  transcript.replaceChildren();
  editor.focus();
});

// --- editor ----------------------------------------------------------------------------

const history: Array<string> = [];
let historyPos = 0;
let draft = "";

function setEditor(text: string): void {
  editor.value = text;
  autosize();
  editor.focus();
  editor.setSelectionRange(text.length, text.length);
}

function autosize(): void {
  editor.style.height = "auto";
  const lines = editor.value.split("\n").length;
  editor.rows = Math.min(Math.max(lines, 3), 14);
  editor.style.height = "";
}

$("editor-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  submit();
});

editor.addEventListener("input", autosize);

editor.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && current) {
    ev.preventDefault();
    abort("Stopped. The interpreter was restarted; definitions are kept.");
    return;
  }
  if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey)) {
    ev.preventDefault();
    submit();
    return;
  }
  if (ev.altKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
    ev.preventDefault();
    if (historyPos === history.length) draft = editor.value;
    historyPos = Math.min(
      Math.max(historyPos + (ev.key === "ArrowUp" ? -1 : 1), 0),
      history.length,
    );
    setEditor(historyPos === history.length ? draft : (history[historyPos] ?? ""));
    return;
  }
  if (ev.key === "Tab" && !ev.altKey && !ev.ctrlKey && !ev.metaKey) {
    ev.preventDefault();
    editRange(ev.shiftKey ? outdent() : "    ");
    return;
  }
  if (ev.key === "Enter" && !ev.shiftKey && !ev.altKey) {
    // Keep the current line's indentation; indent one more after `{`.
    const pos = editor.selectionStart;
    const before = editor.value.slice(0, pos);
    const line = before.slice(before.lastIndexOf("\n") + 1);
    const indent = /^ */.exec(line)?.[0] ?? "";
    const extra = /[{(]\s*$/.test(line) ? "    " : "";
    ev.preventDefault();
    editRange(`\n${indent}${extra}`);
  }
});

function editRange(insert: string | null): void {
  if (insert === null) return;
  editor.setRangeText(insert, editor.selectionStart, editor.selectionEnd, "end");
  editor.dispatchEvent(new Event("input"));
}

function outdent(): string | null {
  const pos = editor.selectionStart;
  const lineStart = editor.value.lastIndexOf("\n", pos - 1) + 1;
  const lead = /^ {1,4}/.exec(editor.value.slice(lineStart))?.[0] ?? "";
  if (!lead) return null;
  editor.setRangeText("", lineStart, lineStart + lead.length, "preserve");
  editor.setSelectionRange(
    Math.max(lineStart, pos - lead.length),
    Math.max(lineStart, pos - lead.length),
  );
  editor.dispatchEvent(new Event("input"));
  return null;
}

// --- examples ----------------------------------------------------------------------------

function loadExample(example: Example, index: number): void {
  setEditor(example.steps[index] ?? "");
  queuedStep = index + 1 < example.steps.length ? { example, index: index + 1 } : null;
  statusEl.textContent = `${example.title}: step ${index + 1} of ${example.steps.length}. Edit it if you like, then run it.`;
}

function advanceExample(): void {
  if (!queuedStep) return;
  const { example, index } = queuedStep;
  loadExample(example, index);
}

const exampleList = $("examples");
for (const ex of EXAMPLES) {
  const b = h(
    "button",
    {},
    h("span", { class: "t", text: ex.title }),
    h("span", { class: "b", text: ex.blurb }),
  );
  b.type = "button";
  b.addEventListener("click", () => loadExample(ex, 0));
  exampleList.append(h("li", {}, b));
}

// --- start ---------------------------------------------------------------------------------

const welcome: HTMLElement | null = h(
  "div",
  { class: "welcome" },
  h("h3", { text: "Welcome to Telos" }),
  h("p", {
    text: "Type an expression such as 1 + 2 and press Ctrl/⌘+Enter, or pick an example on the left. Definitions (fn, effect, impl, error, machine) stay for later inputs.",
  }),
);
transcript.append(welcome);
renderDefs();
startWorker();
editor.value = "1 + 2 * 3";
autosize();
editor.focus();
editor.select();
