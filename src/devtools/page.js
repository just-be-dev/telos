// The devtools page: the runs, and for one of them what it asked, who answered and when.
// Plain JavaScript without imports, so that a server can hand out this file as it is.

const STYLE = `
.telos-dev { --ink: #1c1b19; --soft: #6f6b64; --line: #e3dfd7; --paper: #fbfaf7; --lift: #f3f0ea;
  --host: #2f6fde; --own: #8a5cd0; --task: #9a958b; --bad: #c4382c; --good: #2c7a4b;
  display: grid; grid-template-columns: 15rem minmax(0, 1fr); height: 100%; margin: 0;
  color: var(--ink); background: var(--paper); font: 13px/1.5 system-ui, sans-serif; text-align: left; }
@media (prefers-color-scheme: dark) { .telos-dev { --ink: #ece9e3; --soft: #a19c92; --line: #35322d;
  --paper: #1a1917; --lift: #24221f; --host: #7aa7ff; --own: #bb98f0; --task: #7d786f; --bad: #ff8578;
  --good: #74c996; } }
.telos-dev * { box-sizing: border-box; }
.telos-dev code, .telos-dev pre { font: 12px/1.5 ui-monospace, "IBM Plex Mono", Menlo, monospace; margin: 0; }
.telos-dev button { font: inherit; color: inherit; background: none; border: 0; padding: 0; text-align: left; cursor: pointer; }
.telos-dev :focus-visible { outline: 2px solid var(--host); outline-offset: -2px; }
.telos-dev nav { border-right: 1px solid var(--line); overflow: auto; }
.telos-dev nav button { display: block; width: 100%; padding: .5rem .9rem; border-bottom: 1px solid var(--line); }
.telos-dev nav button:hover { background: var(--lift); }
.telos-dev nav button[aria-current=true] { background: var(--lift); box-shadow: inset 3px 0 var(--host); }
.telos-dev nav small, .telos-dev .soft { color: var(--soft); }
.telos-dev main { display: flex; flex-direction: column; min-width: 0; overflow: hidden; }
.telos-dev header { padding: .9rem 1.2rem .7rem; border-bottom: 1px solid var(--line); }
.telos-dev h1 { font-size: 15px; font-weight: 600; margin: 0 0 .15rem; overflow-wrap: anywhere; }
.telos-dev .tools { display: flex; flex-wrap: wrap; gap: .5rem 1rem; align-items: center; margin-top: .6rem; }
.telos-dev .tools[hidden] { display: none; }
.telos-dev .tools button { border: 1px solid var(--line); border-radius: 5px; padding: .2rem .6rem; }
.telos-dev .tools button:hover { background: var(--lift); }
.telos-dev input[type=search] { font: inherit; color: inherit; background: none; border: 1px solid var(--line);
  border-radius: 5px; padding: .2rem .5rem; width: 13rem; }
.telos-dev .note { margin: .6rem 0 0; padding: .5rem .7rem; border-radius: 5px; background: var(--lift);
  white-space: pre-wrap; overflow-wrap: anywhere; }
.telos-dev .note.bad { box-shadow: inset 3px 0 var(--bad); }
.telos-dev .rows { overflow: auto; flex: 1; }
.telos-dev .row { display: grid; grid-template-columns: minmax(0, 1fr) minmax(8rem, 34%); width: 100%;
  border-bottom: 1px solid var(--line); align-items: center; }
.telos-dev .row:hover, .telos-dev .row[aria-expanded=true] { background: var(--lift); }
.telos-dev .what { padding: .28rem .8rem .28rem 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.telos-dev .bar { position: relative; height: 100%; min-height: 1.7rem; border-left: 1px solid var(--line); }
.telos-dev .bar i { position: absolute; top: 50%; height: 8px; margin-top: -4px; min-width: 3px; border-radius: 3px; background: var(--own); }
.telos-dev .host .bar i { background: var(--host); }
.telos-dev .task .bar i { background: var(--task); opacity: .55; }
.telos-dev .open .bar i { opacity: .5; }
.telos-dev .failed .bar i { background: var(--bad); }
.telos-dev .bar span { position: absolute; top: 50%; transform: translateY(-50%); color: var(--soft); font-size: 11px; padding: 0 .4rem; white-space: nowrap; }
.telos-dev .bar .inside { top: 0; transform: none; line-height: 1; color: var(--ink); }
.telos-dev .by { color: var(--own); } .telos-dev .host .by { color: var(--host); }
.telos-dev .bad-text { color: var(--bad); } .telos-dev .good-text { color: var(--good); }
.telos-dev dl { grid-column: 1 / -1; display: grid; grid-template-columns: 7rem minmax(0, 1fr); gap: .25rem .8rem;
  margin: 0; padding: .6rem 1.2rem .8rem; background: var(--lift); border-bottom: 1px solid var(--line); }
.telos-dev dt { color: var(--soft); } .telos-dev dd { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
.telos-dev .empty { padding: 2rem 1.2rem; color: var(--soft); }
@media (max-width: 44rem) { .telos-dev { grid-template-columns: 1fr; grid-template-rows: 9rem minmax(0, 1fr); }
  .telos-dev nav { border-right: 0; border-bottom: 1px solid var(--line); } }
`;

/** An element with attributes and children; text is only ever text. */
function el(tag, attributes = {}, ...children) {
  const e = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (name.startsWith("on")) e.addEventListener(name.slice(2), value);
    else if (value !== undefined && value !== false) e.setAttribute(name, String(value));
  }
  e.append(...children.filter((c) => c !== undefined && c !== ""));
  return e;
}

export const time = (ms) =>
  ms < 1
    ? "<1 ms"
    : ms < 1000
      ? `${Math.round(ms)} ms`
      : `${(ms / 1000).toFixed(ms < 10000 ? 2 : 1)} s`;

/** The spans of `run` in the order to show them, each under the one it happened in. */
export function outline(run) {
  const under = new Map();
  const known = new Set(run.spans.map((s) => s.id));
  for (const s of run.spans) {
    const parent = known.has(s.parent) ? s.parent : 0;
    if (!under.has(parent)) under.set(parent, []);
    under.get(parent).push(s);
  }
  const out = [];
  const work = (under.get(0) ?? []).map((span) => ({ span, depth: 0 })).reverse();
  while (work.length > 0) {
    const next = work.pop();
    out.push(next);
    const inner = (under.get(next.span.id) ?? []).map((span) => ({ span, depth: next.depth + 1 }));
    work.push(...inner.reverse());
  }
  return out;
}

/** What a run that still goes waits for: the open operations with nothing open inside. */
export function waits(run) {
  if (run.status !== "running") return [];
  const open = run.spans.filter((s) => s.end === undefined);
  const parents = new Set(open.map((s) => s.parent));
  return open.filter((s) => s.kind === "operation" && !parents.has(s.id));
}

/** The time that the bars stand for. A long wait at the end of a run that still goes leaves room for the rest. */
function shownTime(run, now) {
  if (run.duration !== undefined) return Math.max(run.duration, 0.01);
  const last = run.spans.reduce((t, s) => Math.max(t, s.end ?? s.start), 0);
  return Math.min(now, Math.max(last * 2, 1));
}

const matches = (span, text) =>
  text === "" ||
  `${span.name}(${span.args}) ${span.value ?? ""} ${span.by} ${span.task}`
    .toLowerCase()
    .includes(text);

const STATUS = {
  running: "waiting",
  done: "done",
  failed: "failed",
  cancelled: "cancelled",
  abandoned: "given up",
};

/** Whether the run or the operation went wrong in a way to look at. */
const isBad = (run) => run.status === "failed" || (run.value ?? "").startsWith("Err(");

/** See page.d.ts. */
export function mount(root, source) {
  const runs = new Map(source.runs.map((r) => [r.id, r]));
  let chosen; // The run to look at; the newest until one is picked.
  let opened; // The span whose details show.
  let find = "";
  let hosts = false;
  let due = false;

  const list = el("nav", { "aria-label": "Runs" });
  const title = el("h1");
  const about = el("div", { class: "soft" });
  const notes = el("div");
  const rows = el("div", { class: "rows" });
  const search = el("input", {
    type: "search",
    placeholder: "Find an operation or a value",
    "aria-label": "Find an operation or a value",
    oninput: () => {
      find = search.value.trim().toLowerCase();
      draw();
    },
  });
  const only = el("input", {
    type: "checkbox",
    onchange: () => {
      hosts = only.checked;
      draw();
    },
  });
  const save = el(
    "button",
    { type: "button", onclick: () => void download() },
    "Save for telos debug",
  );
  const tools = el(
    "div",
    { class: "tools" },
    search,
    el("label", {}, only, " Only what the host answers"),
    save,
  );
  const page = el(
    "div",
    { class: "telos-dev" },
    list,
    el("main", {}, el("header", {}, title, about, notes, tools), rows),
  );
  root.append(el("style", {}, STYLE), page);

  const current = () => runs.get(chosen) ?? [...runs.values()].at(-1);

  async function download() {
    const run = current();
    if (run === undefined) return;
    const recording = await source.recording(run.id);
    const name = `${run.entry}-${run.id}.telos-run.json`;
    const blob = new Blob([JSON.stringify(recording, null, 1)], { type: "application/json" });
    const link = el("a", { href: URL.createObjectURL(blob), download: name });
    link.click();
    URL.revokeObjectURL(link.href);
    saved.set(run.id, `telos debug --replay ${name}`);
    draw();
  }
  const saved = new Map();

  /** Draw at the next frame, once however much happened. */
  function draw() {
    if (due) return;
    due = true;
    requestAnimationFrame(() => {
      due = false;
      const run = current();
      drawList(run);
      drawRun(run);
    });
  }

  /** Give `box` new children. Its scroll position stays, and the focus on a button with this `data-key`. */
  function refill(box, ...children) {
    const at = box.scrollTop;
    // In a shadow root, the document only knows of the element around it.
    const focused = root.getRootNode().activeElement;
    const key = box.contains(focused) ? focused.getAttribute("data-key") : null;
    box.replaceChildren(...children);
    box.scrollTop = at;
    if (key !== null)
      box.querySelector(`[data-key="${CSS.escape(key)}"]`)?.focus({ preventScroll: true });
  }

  function drawList(shown) {
    refill(
      list,
      ...[...runs.values()].reverse().map((run) =>
        el(
          "button",
          {
            type: "button",
            "aria-current": run === shown,
            "data-key": run.id,
            onclick: () => {
              chosen = run.id;
              opened = undefined;
              draw();
            },
          },
          el(
            "code",
            {},
            `${run.entry}(${run.args.length > 40 ? `${run.args.slice(0, 40)}...` : run.args})`,
          ),
          el("br"),
          el(
            "small",
            { class: isBad(run) ? "bad-text" : "" },
            `#${run.id} ${STATUS[run.status]}${run.duration === undefined ? "" : `, ${time(run.duration)}`}`,
          ),
        ),
      ),
    );
  }

  function drawRun(run) {
    tools.hidden = run === undefined;
    if (run === undefined) {
      title.textContent = "No runs yet";
      about.textContent = "They show here as soon as the app runs a Telos program.";
      rows.replaceChildren();
      notes.replaceChildren();
      return;
    }
    title.replaceChildren(el("code", {}, `${run.entry}(${run.args})`));
    about.textContent = [
      run.file,
      new Date(run.startedAt).toLocaleTimeString(),
      STATUS[run.status],
      run.duration === undefined ? "" : time(run.duration),
    ]
      .filter((t) => t !== "")
      .join(" · ");
    const now = run.duration ?? Math.max(Date.now() - run.startedAt, 1);
    const waiting = waits(run);
    notes.replaceChildren(
      ...(run.error === undefined
        ? []
        : [
            el(
              "pre",
              { class: "note bad" },
              [run.error, ...(run.related ?? []).map((r) => `    ${r}`)].join("\n"),
            ),
          ]),
      ...(run.value === undefined
        ? []
        : [el("pre", { class: isBad(run) ? "note bad" : "note" }, `returned ${run.value}`)]),
      ...(waiting.length === 0
        ? []
        : [
            el(
              "pre",
              { class: "note" },
              waiting
                .map(
                  (s) =>
                    `waits for ${s.by === "host" ? "the host" : s.by} to answer ${s.name}(${s.args}), ${time(now - s.start)}, task ${s.task}`,
                )
                .join("\n"),
            ),
          ]),
      ...(saved.has(run.id)
        ? [
            el(
              "pre",
              { class: "note" },
              `Saved. In that folder, this goes through it both ways:\n${saved.get(run.id)}`,
            ),
          ]
        : []),
    );
    refill(
      rows,
      ...outline(run)
        .filter(({ span }) => (!hosts || span.by === "host") && matches(span, find))
        .flatMap(({ span, depth }) => row(run, span, hosts || find !== "" ? 0 : depth, now)),
      ...(run.spans.length === 0
        ? [el("div", { class: "empty" }, "No operations in this run.")]
        : []),
      ...(run.dropped > 0
        ? [el("div", { class: "empty" }, `${run.dropped} more weren't kept.`)]
        : []),
    );
  }

  function row(run, span, depth, now) {
    const end = span.end ?? now;
    const scale = shownTime(run, now);
    const left = Math.min((span.start / scale) * 100, 99.5);
    const width = Math.max(((Math.min(end, scale) - span.start) / scale) * 100, 0);
    const failed = span.outcome === "defect" || span.outcome === "error";
    const kind = span.kind === "task" ? "task" : span.by === "host" ? "host" : "own";
    const open = opened === span.id;
    const result =
      span.end === undefined
        ? ""
        : span.outcome === "ok"
          ? (span.value ?? "")
          : [span.outcome, span.value ?? ""].join(" ").trim();
    const line = el(
      "button",
      {
        type: "button",
        class: ["row", kind, failed ? "failed" : "", span.end === undefined ? "open" : ""].join(
          " ",
        ),
        "aria-expanded": open,
        "data-key": span.id,
        onclick: () => {
          opened = open ? undefined : span.id;
          draw();
        },
      },
      el(
        "span",
        { class: "what", style: `padding-left: ${1.2 + depth * 1.1}rem` },
        el("code", {}, span.kind === "task" ? span.name : `${span.name}(${span.args})`),
        ...(result === ""
          ? []
          : [" ", el("code", { class: failed ? "bad-text" : "good-text" }, `= ${result}`)]),
        ...(span.by === "" ? [] : [" ", el("small", { class: "by" }, span.by)]),
      ),
      el(
        "span",
        { class: "bar" },
        el("i", { style: `left: ${left}%; width: ${Math.min(width, 100 - left)}%` }),
        el(
          "span",
          {
            class: left + width > 80 && left < 20 ? "inside" : "",
            style:
              left + width > 80
                ? `right: ${left < 20 ? 0 : 100 - left}%`
                : `left: ${left + width}%`,
          },
          time(end - span.start),
        ),
      ),
    );
    return open ? [line, details(span, end)] : [line];
  }

  function details(span, end) {
    const entries = [
      ["arguments", span.args],
      ["result", [span.outcome === "ok" ? "" : span.outcome, span.value].filter(Boolean).join(" ")],
      ["answered by", span.by],
      ["task", span.task],
      ["from", `${time(span.start)} to ${span.end === undefined ? "now" : time(end)}`],
    ];
    return el(
      "dl",
      {},
      ...entries
        .filter(([, v]) => v)
        .flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, el("code", {}, v))]),
    );
  }

  const stop = source.subscribe((run) => {
    runs.set(run.id, run);
    draw();
  });
  // What waits gets longer.
  const clock = setInterval(() => {
    if (current()?.status === "running") draw();
  }, 500);
  draw();
  return () => {
    stop();
    clearInterval(clock);
    root.replaceChildren();
  };
}
