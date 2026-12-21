// A small TextMate tokenizer for one self-contained grammar on the browser's own
// RegExp engine. It follows vscode-textmate's algorithm (earliest match wins, ties
// go to the earlier pattern, begin/end regions on a rule stack carried from line
// to line, nested captures, endless-loop guards) for the subset of the format
// syntaxes/telos.tmLanguage.json uses: match, begin/end, captures with names and
// patterns, include of #repository, $self and $base. `compile` rejects anything
// else, so a grammar change that needs more fails the build instead of colouring
// wrongly. test/engine.test.ts checks it token for token against vscode-textmate.

export interface RawCapture {
  readonly name?: string;
  readonly patterns?: ReadonlyArray<RawRule>;
}

export interface RawRule {
  readonly name?: string;
  readonly contentName?: string;
  readonly match?: string;
  readonly begin?: string;
  readonly end?: string;
  readonly include?: string;
  readonly captures?: Readonly<Record<string, RawCapture>>;
  readonly beginCaptures?: Readonly<Record<string, RawCapture>>;
  readonly endCaptures?: Readonly<Record<string, RawCapture>>;
  readonly patterns?: ReadonlyArray<RawRule>;
  readonly repository?: Readonly<Record<string, RawRule>>;
  readonly comment?: string;
}

export interface RawGrammar {
  readonly scopeName: string;
  readonly patterns: ReadonlyArray<RawRule>;
  readonly repository?: Readonly<Record<string, RawRule>>;
}

/** The grammar uses a part of the TextMate format this engine does not implement. */
export class UnsupportedGrammar extends Error {
  override readonly name = "UnsupportedGrammar";
}

const RULE_KEYS = new Set([
  "name",
  "contentName",
  "match",
  "begin",
  "end",
  "include",
  "captures",
  "beginCaptures",
  "endCaptures",
  "patterns",
  "repository",
  "comment",
]);
const CAPTURE_KEYS = new Set(["name", "patterns", "comment"]);

/**
 * A pattern list as written: rules and the lists that includes and pattern-only rules
 * stand for. Lists can include each other, so they are flattened on first use, when
 * every list is complete.
 */
interface PatternList {
  readonly items: Array<Rule | PatternList>;
  flat: ReadonlyArray<Rule> | undefined;
}

/** The rules a list stands for, in order, each once (an earlier copy wins every tie anyway). */
export const rulesOf = (list: PatternList): ReadonlyArray<Rule> => {
  if (list.flat !== undefined) return list.flat;
  const out: Array<Rule> = [];
  const seenRules = new Set<Rule>();
  const seenLists = new Set<PatternList>();
  const visit = (l: PatternList) => {
    if (seenLists.has(l)) return;
    seenLists.add(l);
    for (const item of l.items) {
      if ("items" in item) visit(item);
      else if (!seenRules.has(item)) {
        seenRules.add(item);
        out.push(item);
      }
    }
  };
  visit(list);
  list.flat = out;
  return out;
};

interface Capture {
  readonly name: string | undefined;
  /** Patterns to tokenize the captured text with, when present. */
  readonly patterns: PatternList | undefined;
}

type Captures = ReadonlyArray<Capture | undefined>;

interface MatchRule {
  readonly kind: "match";
  readonly name: string | undefined;
  readonly regex: RegExp;
  captures: Captures;
}

interface BeginEndRule {
  readonly kind: "beginEnd";
  readonly name: string | undefined;
  readonly contentName: string | undefined;
  readonly begin: RegExp;
  readonly endSource: string;
  /** The end regex, when it has no back-references to the begin match. */
  readonly end: RegExp | undefined;
  beginCaptures: Captures;
  endCaptures: Captures;
  readonly patterns: PatternList;
}

type Rule = MatchRule | BeginEndRule;

const BACKREF = /\\(\d+)/;

const regex = (source: string, where: string): RegExp => {
  try {
    return new RegExp(source, "dg");
  } catch (error) {
    throw new UnsupportedGrammar(`${where}: ${String(error)}`);
  }
};

/** A compiled grammar. */
export interface Grammar {
  readonly scopeName: string;
  readonly root: PatternList;
}

type Repos = ReadonlyArray<Readonly<Record<string, RawRule>>>;

/** Compile a grammar, rejecting what the engine does not implement. */
export const compile = (raw: RawGrammar): Grammar => {
  const compiled = new Map<RawRule, Rule | PatternList>();
  const rootRepo = raw.repository ?? {};
  const rootRaw: RawRule = { patterns: raw.patterns };

  const resolve = (include: string, repos: Repos, where: string): { rule: RawRule; repos: Repos } => {
    if (include === "$self" || include === "$base") return { rule: rootRaw, repos: [rootRepo] };
    if (!include.startsWith("#")) throw new UnsupportedGrammar(`${where}: include ${include}`);
    const key = include.slice(1);
    for (let i = repos.length - 1; i >= 0; i--) {
      const found = repos[i]?.[key];
      if (found !== undefined) return { rule: found, repos: repos.slice(0, i + 1) };
    }
    throw new UnsupportedGrammar(`${where}: no repository entry ${include}`);
  };

  const captures = (
    raw: Readonly<Record<string, RawCapture>> | undefined,
    repos: Repos,
    where: string,
  ): Captures => {
    const out: Array<Capture | undefined> = [];
    for (const [key, capture] of Object.entries(raw ?? {})) {
      if (!/^\d+$/.test(key)) throw new UnsupportedGrammar(`${where}: capture key ${key}`);
      for (const k of Object.keys(capture)) {
        if (!CAPTURE_KEYS.has(k)) throw new UnsupportedGrammar(`${where}.${key}: key ${k}`);
      }
      if (capture.name?.includes("$")) throw new UnsupportedGrammar(`${where}.${key}: name references`);
      out[Number(key)] = {
        name: capture.name,
        patterns: capture.patterns ? list(capture.patterns, repos, `${where}.${key}`) : undefined,
      };
    }
    return out;
  };

  const list = (patterns: ReadonlyArray<RawRule>, repos: Repos, where: string): PatternList => ({
    items: patterns.map((p, i) => one(p, repos, `${where}[${i}]`)),
    flat: undefined,
  });

  const one = (rule: RawRule, repos: Repos, where: string): Rule | PatternList => {
    for (const k of Object.keys(rule)) {
      if (!RULE_KEYS.has(k)) throw new UnsupportedGrammar(`${where}: key ${k}`);
    }
    if (rule.include !== undefined) {
      const target = resolve(rule.include, repos, where);
      return one(target.rule, target.repos, `${where} ${rule.include}`);
    }
    const done = compiled.get(rule);
    if (done !== undefined) return done;
    if (rule.name?.includes("$") || rule.contentName?.includes("$")) {
      throw new UnsupportedGrammar(`${where}: scope name references`);
    }
    const scope = rule.repository ? [...repos, rule.repository] : repos;
    if (rule.match !== undefined) {
      const r: MatchRule = { kind: "match", name: rule.name, regex: regex(rule.match, where), captures: [] };
      compiled.set(rule, r);
      r.captures = captures(rule.captures, scope, `${where}.captures`);
      return r;
    }
    if (rule.begin !== undefined) {
      if (rule.end === undefined) throw new UnsupportedGrammar(`${where}: begin without end`);
      const patterns: PatternList = { items: [], flat: undefined };
      const r: BeginEndRule = {
        kind: "beginEnd",
        name: rule.name,
        contentName: rule.contentName,
        begin: regex(rule.begin, where),
        endSource: rule.end,
        end: BACKREF.test(rule.end) ? undefined : regex(rule.end, `${where}.end`),
        beginCaptures: [],
        endCaptures: [],
        patterns,
      };
      compiled.set(rule, r);
      r.beginCaptures = captures(rule.beginCaptures ?? rule.captures, scope, `${where}.beginCaptures`);
      r.endCaptures = captures(rule.endCaptures ?? rule.captures, scope, `${where}.endCaptures`);
      patterns.items.push(...list(rule.patterns ?? [], scope, `${where}.patterns`).items);
      return r;
    }
    if (rule.patterns !== undefined) {
      const group: PatternList = { items: [], flat: undefined };
      compiled.set(rule, group);
      group.items.push(...list(rule.patterns, scope, `${where}.patterns`).items);
      return group;
    }
    throw new UnsupportedGrammar(`${where}: rule with no match, begin, include or patterns`);
  };

  const root = list(raw.patterns, [rootRepo], "patterns");
  // Flatten every list now, so tokenizing never meets a list still being built.
  const all = new Set<PatternList>([root]);
  for (const c of compiled.values()) {
    if ("items" in c) all.add(c);
    else if (c.kind === "beginEnd") all.add(c.patterns);
    if (!("items" in c)) {
      const caps = c.kind === "match" ? c.captures : [...c.beginCaptures, ...c.endCaptures];
      for (const cap of caps) if (cap?.patterns) all.add(cap.patterns);
    }
  }
  for (const l of all) rulesOf(l);
  return { scopeName: raw.scopeName, root };
};

// --- tokenizing ----------------------------------------------------------------------------

/** The rule stack between lines: immutable, so a line's state can be kept and reused. */
export interface StackFrame {
  readonly parent: StackFrame | undefined;
  readonly rule: BeginEndRule | undefined;
  readonly patterns: ReadonlyArray<Rule>;
  readonly end: RegExp | undefined;
  /** Scopes of the region itself (its name), for its begin and end tokens. */
  readonly nameScopes: ReadonlyArray<string>;
  /** Scopes inside the region (name and contentName). */
  readonly contentScopes: ReadonlyArray<string>;
  /** Scan position on the current line when the frame was pushed; -1 from an earlier line. */
  readonly enterPos: number;
  readonly depth: number;
}

export const initialStack = (grammar: Grammar): StackFrame => ({
  parent: undefined,
  rule: undefined,
  patterns: rulesOf(grammar.root),
  end: undefined,
  nameScopes: [grammar.scopeName],
  contentScopes: [grammar.scopeName],
  enterPos: -1,
  depth: 1,
});

/** A token: columns [start, end) of the line and its scope stack, outermost first. */
export interface Token {
  readonly start: number;
  readonly end: number;
  readonly scopes: ReadonlyArray<string>;
}

export interface LineResult {
  readonly tokens: ReadonlyArray<Token>;
  readonly stack: StackFrame;
  /** The step budget ran out and the rest of the line kept the scopes it had. */
  readonly stoppedEarly: boolean;
}

export interface Limits {
  /** Regex matching rounds per line before the rest of the line is left as it is. */
  readonly stepsPerLine: number;
}

export const DEFAULT_LIMITS: Limits = { stepsPerLine: 5000 };

const scopeCache = new WeakMap<ReadonlyArray<string>, Map<string, ReadonlyArray<string>>>();

/** `scopes` plus `name`, interned so equal stacks are the same array. */
const withScope = (scopes: ReadonlyArray<string>, name: string | undefined): ReadonlyArray<string> => {
  if (name === undefined || name === "") return scopes;
  let byName = scopeCache.get(scopes);
  if (byName === undefined) {
    byName = new Map();
    scopeCache.set(scopes, byName);
  }
  let out = byName.get(name);
  if (out === undefined) {
    out = [...scopes, ...name.split(" ").filter((s) => s !== "")];
    byName.set(name, out);
  }
  return out;
};

const escapeRegExp = (s: string): string => s.replace(/[-\\{}*+?|^$.,[\]()#\s]/g, "\\$&");

/** The stack as the next line sees it: every enter position reset to -1. */
const fromEarlierLine = (frame: StackFrame): StackFrame => {
  let clean = true;
  for (let f: StackFrame | undefined = frame; f !== undefined; f = f.parent) {
    if (f.enterPos !== -1) clean = false;
  }
  if (clean) return frame;
  const reset = (f: StackFrame): StackFrame => ({
    ...f,
    parent: f.parent === undefined ? undefined : reset(f.parent),
    enterPos: -1,
  });
  return reset(frame);
};

class Producer {
  readonly tokens: Array<Token> = [];
  last = 0;
  produce(scopes: ReadonlyArray<string>, end: number): void {
    if (end <= this.last) return;
    const prev = this.tokens[this.tokens.length - 1];
    if (prev !== undefined && prev.scopes === scopes && prev.end === this.last) {
      this.tokens[this.tokens.length - 1] = { start: prev.start, end, scopes };
    } else {
      this.tokens.push({ start: this.last, end, scopes });
    }
    this.last = end;
  }
}

/** Earliest match of each regex at or after a position, memoised per line string. */
type SearchCache = Map<RegExp, { readonly from: number; readonly match: RegExpExecArray | null }>;

const search = (re: RegExp, line: string, pos: number, cache: SearchCache): RegExpExecArray | null => {
  // A search from an earlier position that found nothing, or found a match at or after
  // `pos`, answers this one too: a match at a given index does not depend on lastIndex.
  const hit = cache.get(re);
  if (hit !== undefined && hit.from <= pos && (hit.match === null || hit.match.index >= pos)) {
    return hit.match;
  }
  re.lastIndex = pos;
  const match = re.exec(line);
  cache.set(re, { from: pos, match });
  return match;
};

interface Budget {
  steps: number;
  stopped: boolean;
}

/** Tokenize one line (without its line break), from the stack the previous line left. */
export const tokenizeLine = (
  line: string,
  start: StackFrame,
  limits: Limits = DEFAULT_LIMITS,
): LineResult => {
  const producer = new Producer();
  const budget: Budget = { steps: limits.stepsPerLine, stopped: false };
  const stack = run(line, fromEarlierLine(start), 0, producer, budget);
  producer.produce(stack.contentScopes, line.length);
  return { tokens: producer.tokens, stack, stoppedEarly: budget.stopped };
};

// vscode-textmate's _tokenizeString, for the rules this engine compiles.
const run = (
  line: string,
  initial: StackFrame,
  from: number,
  producer: Producer,
  budget: Budget,
): StackFrame => {
  const cache: SearchCache = new Map();
  const length = line.length;
  let stack = initial;
  let pos = from;
  for (;;) {
    if (budget.steps-- <= 0) {
      budget.stopped = true;
      producer.produce(stack.contentScopes, length);
      return stack;
    }
    // The region's end is tried first; ties go to the earlier candidate.
    let match: RegExpExecArray | null = null;
    let rule: Rule | undefined;
    if (stack.end !== undefined) match = search(stack.end, line, pos, cache);
    for (const candidate of stack.patterns) {
      if (match !== null && match.index === pos) break;
      const m = search(candidate.kind === "match" ? candidate.regex : candidate.begin, line, pos, cache);
      if (m !== null && (match === null || m.index < match.index)) {
        match = m;
        rule = candidate;
      }
    }
    if (match === null) {
      producer.produce(stack.contentScopes, length);
      return stack;
    }
    const m = match;
    const mEnd = m.index + m[0].length;
    const advanced = mEnd > pos;

    if (rule === undefined) {
      // The end of the current region.
      const popped = stack;
      producer.produce(popped.contentScopes, m.index);
      handleCaptures(line, popped, popped.nameScopes, popped.rule?.endCaptures ?? [], m, producer, budget);
      producer.produce(popped.nameScopes, mEnd);
      if (!advanced && popped.enterPos === pos) {
        // Pushed and popped without advancing: keep the region, give up on the line.
        producer.produce(popped.nameScopes, length);
        return popped;
      }
      stack = popped.parent ?? popped;
      pos = mEnd;
      continue;
    }

    producer.produce(stack.contentScopes, m.index);
    const nameScopes = withScope(stack.contentScopes, rule.name);

    if (rule.kind === "match") {
      handleCaptures(line, stack, nameScopes, rule.captures, m, producer, budget);
      producer.produce(nameScopes, mEnd);
      if (!advanced) {
        // An empty match: pop the region and give up on the line.
        stack = stack.parent ?? stack;
        producer.produce(stack.contentScopes, length);
        return stack;
      }
      pos = mEnd;
      continue;
    }

    const end =
      rule.end ??
      regex(
        rule.endSource.replace(/\\(\d+)/g, (_, n: string) => escapeRegExp(m[Number(n)] ?? "")),
        "end",
      );
    const before = stack;
    stack = {
      parent: before,
      rule,
      patterns: rulesOf(rule.patterns),
      end,
      nameScopes,
      contentScopes: nameScopes,
      enterPos: pos,
      depth: before.depth + 1,
    };
    handleCaptures(line, stack, nameScopes, rule.beginCaptures, m, producer, budget);
    producer.produce(nameScopes, mEnd);
    stack = { ...stack, contentScopes: withScope(nameScopes, rule.contentName) };
    if (!advanced && sameRuleAt(before, rule, pos)) {
      // The same rule pushed again without advancing: an endless loop.
      producer.produce(before.contentScopes, length);
      return before;
    }
    pos = mEnd;
  }
};

const sameRuleAt = (stack: StackFrame, rule: BeginEndRule, pos: number): boolean => {
  for (let f: StackFrame | undefined = stack; f !== undefined && f.enterPos === pos; f = f.parent) {
    if (f.rule === rule) return true;
  }
  return false;
};

const handleCaptures = (
  line: string,
  stack: StackFrame,
  base: ReadonlyArray<string>,
  captures: Captures,
  m: RegExpExecArray,
  producer: Producer,
  budget: Budget,
): void => {
  const indices = m.indices;
  if (captures.length === 0 || indices === undefined) return;
  const matchEnd = m.index + m[0].length;
  const open: Array<{ readonly scopes: ReadonlyArray<string>; readonly end: number }> = [];
  const n = Math.min(captures.length, indices.length);
  for (let i = 0; i < n; i++) {
    const capture = captures[i];
    const at = indices[i];
    if (capture === undefined || at === undefined) continue;
    const [cs, ce] = at;
    if (ce === cs) continue;
    if (cs > matchEnd) break;
    for (let top = open[open.length - 1]; top !== undefined && top.end <= cs; top = open[open.length - 1]) {
      producer.produce(top.scopes, top.end);
      open.pop();
    }
    const outer = open[open.length - 1]?.scopes ?? base;
    producer.produce(outer, cs);
    if (capture.patterns !== undefined) {
      // Tokenize the captured text with the capture's patterns, on the line cut at its end.
      const scopes = withScope(base, capture.name);
      const frame: StackFrame = {
        parent: stack,
        rule: undefined,
        patterns: rulesOf(capture.patterns),
        end: undefined,
        nameScopes: scopes,
        contentScopes: scopes,
        enterPos: cs,
        depth: stack.depth + 1,
      };
      const after = run(line.slice(0, ce), frame, cs, producer, budget);
      producer.produce(after.contentScopes, ce);
      continue;
    }
    if (capture.name !== undefined) open.push({ scopes: withScope(outer, capture.name), end: ce });
  }
  for (let top = open.pop(); top !== undefined; top = open.pop()) producer.produce(top.scopes, top.end);
};

/** Tokenize lines in order, carrying the stack from `start` (the grammar's root by default). */
export const tokenizeLines = (
  grammar: Grammar,
  lines: ReadonlyArray<string>,
  start: StackFrame = initialStack(grammar),
  limits: Limits = DEFAULT_LIMITS,
): { readonly lines: ReadonlyArray<LineResult>; readonly stack: StackFrame } => {
  let stack = start;
  const out: Array<LineResult> = [];
  for (const line of lines) {
    const r = tokenizeLine(line, stack, limits);
    out.push(r);
    stack = r.stack;
  }
  return { lines: out, stack };
};
