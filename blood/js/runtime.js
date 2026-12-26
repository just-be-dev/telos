// oxlint-disable no-unused-vars -- what the compiler writes behind this uses the names with `$`
//
// The part of a compiled program that is the same for every program: values, effects and handlers,
// tasks, and the host's side of a run. `telos compile --js` puts it in front of the program's own code.
//
// A Telos function is a JavaScript function that calls others directly. When one needs something its
// JavaScript stack can't do (perform an operation, install an implementation, wait, recurse too
// deeply), it returns `$S`. Every function on the way out sees that, keeps its place and its variables
// in a frame, and returns `$S` too. What is left is what blood/runtime works on: a stack of frames in
// the heap, which can be cut, kept and put back. `drive` carries out the operation there and goes on.
//
// The names a program's own code uses start with `$`. The rest follows blood/runtime file by file, in
// its words: see handlers.blood, tasks.blood, scheduler.blood, actors.blood and trace.blood there.

// --- values --------------------------------------------------------------------------------------
//
// An Int is a number while it is exact as one, and a BigInt beyond that, never both for one value.
// Bools and Strings are JavaScript's. The rest are the classes below.

const LIMIT = 9007199254740991;

/** Of a function's result: it isn't one, `M.sig` says what happened. */
const $S = { signal: true };
/** The value `()`. */
const $U = Object.freeze({ unit: true });

class $Float {
  constructor(v) {
    this.v = v;
  }
}
/** A list: its items, and the edit token of the `mut` variable that made it (data.blood). */
class $List {
  constructor(a, t) {
    this.a = a;
    this.t = t;
  }
}
class $Range {
  constructor(a, b) {
    this._0 = a;
    this._1 = b;
  }
}
/** `Range.by(range, step)`. */
class $Stepped {
  constructor(a, b, step) {
    this._0 = a;
    this._1 = b;
    this._2 = step;
  }
}
/** `String.scalars(text)`. */
class $Scalars {
  constructor(text) {
    this._0 = text;
  }
}
/** A `mut` variable that a closure or the body of a `given` can see, and its edit token. */
class $Box {
  constructor(v, t = 0) {
    this.v = v;
    this.t = t;
  }
}
/** A function: its code, how many arguments it takes, and up to three of the values it uses, or all in `x`. */
class $Fn {
  constructor(u, n, name, c0, c1, c2, more) {
    this.u = u;
    this.n = n;
    this.name = name;
    // What it captured.
    this.c0 = c0;
    this.c1 = c1;
    this.c2 = c2;
    this.more = more;
  }
}
class $Partial {
  constructor(f, holes, args) {
    this.f = f;
    this.holes = holes;
    this.args = args;
  }
}
/** An open place of a partial call. */
const $HOLE = { hole: true };

class $Tuple {}
class $T2 extends $Tuple {
  constructor(a, b) {
    super();
    this._0 = a;
    this._1 = b;
  }
}
class $T3 extends $Tuple {
  constructor(a, b, c) {
    super();
    this._0 = a;
    this._1 = b;
    this._2 = c;
  }
}
class $TN extends $Tuple {
  constructor(items) {
    super();
    for (let i = 0; i < items.length; i++) this["_" + i] = items[i];
    this.size = items.length;
  }
}
$T2.prototype.size = 2;
$T3.prototype.size = 3;
const tupleOf = (items) =>
  items.length === 2
    ? new $T2(items[0], items[1])
    : items.length === 3
      ? new $T3(items[0], items[1], items[2])
      : items.length === 0
        ? $U
        : new $TN(items);

/** A constructor: `family` is `Result`, `Option`, `error` or the name of a union. */
class Ctor {
  constructor(family, kind, tag, n) {
    this.family = family;
    /** `F_RESULT`, `F_OPTION`, `F_ERROR` or `F_NAMED`. */
    this.kind = kind;
    this.tag = tag;
    this.n = n;
    this.e = kind === F_ERROR;
  }
}
const F_RESULT = 0;
const F_OPTION = 1;
const F_ERROR = 2;
const F_NAMED = 3;

/** A value of a union, an option, a result or an error: its constructor and fields. */
class $V {}
class $V0 extends $V {
  constructor(c) {
    super();
    this.k = c;
  }
}
class $V1 extends $V {
  constructor(c, a) {
    super();
    this.k = c;
    this._0 = a;
  }
}
class $V2 extends $V {
  constructor(c, a, b) {
    super();
    this.k = c;
    this._0 = a;
    this._1 = b;
  }
}
class $VN extends $V {
  constructor(c, items) {
    super();
    this.k = c;
    for (let i = 0; i < items.length; i++) this["_" + i] = items[i];
  }
}

const ctors = new Map();
/** The constructor `tag` of `family`: one object for each, so that values can be told apart by it. */
function $ctor(kind, family, tag, n) {
  const key = kind + family + "\0" + tag;
  let c = ctors.get(key);
  if (c === undefined) {
    c = new Ctor(family, kind, tag, n);
    c.none = n === 0 ? new $V0(c) : undefined;
    ctors.set(key, c);
  }
  return c;
}
const $OK = $ctor(F_RESULT, "Result", "Ok", 1);
const $ERR = $ctor(F_RESULT, "Result", "Err", 1);
const $SOME = $ctor(F_OPTION, "Option", "Some", 1);
const $NONE = $ctor(F_OPTION, "Option", "None", 0).none;
const $Ok = (v) => new $V1($OK, v);
const $Err = (v) => new $V1($ERR, v);
const $Some = (v) => new $V1($SOME, v);
const variant = (c, items) =>
  items.length === 0
    ? c.none
    : items.length === 1
      ? new $V1(c, items[0])
      : items.length === 2
        ? new $V2(c, items[0], items[1])
        : new $VN(c, items);

const $isErr = (v) => v instanceof $V && v.k.e;
const isVariantOf = (v, c) => v instanceof $V && v.k === c;
const isResult = (v) => v instanceof $V && v.k.kind === F_RESULT;
const isOption = (v) => v instanceof $V && v.k.kind === F_OPTION;
const $isInt = (v) => typeof v === "number" || typeof v === "bigint";

/** A record: its fields as `$name`, in the order of their names, and an edit token like a list's. */
class $Rec {}
const shapes = new Map();
/** The class of the records with these fields, which are in order. */
function $shape(...names) {
  const key = names.join();
  let made = shapes.get(key);
  if (made === undefined) {
    // One class for each set of fields, however a record comes by them, so that reads stay fast.
    made = class extends $Rec {
      constructor(...values) {
        super();
        for (let i = 0; i < names.length; i++) this["$" + names[i]] = values[i];
        this.t = values[names.length];
      }
    };
    $shaped(made, names);
  }
  return made;
}

/** `made` is that class: its constructor takes the fields and the token. */
function $shaped(made, names) {
  made.prototype.names = names;
  shapes.set(names.join(), made);
}

/** The record of these fields: a later field replaces an earlier one of the same name. */
function recordOf(fields) {
  const m = new Map();
  for (const [name, v] of fields) m.set(name, v);
  const names = [...m.keys()].sort(textOrder);
  return new ($shape(...names))(...names.map((x) => m.get(x)), 0);
}
/** The class of the records of class `from` with a field `name` too, and where that is among the names. */
function extended(from, name) {
  const steps = (from.steps ??= new Map());
  let step = steps.get(name);
  if (step === undefined) {
    const { names } = from.prototype;
    let at = 0;
    while (at < names.length && textOrder(names[at], name) < 0) at++;
    const has = names[at] === name;
    step = { to: has ? from : $shape(...names.slice(0, at), name, ...names.slice(at)), at, has };
    steps.set(name, step);
  }
  return step;
}
/** A record literal with spreads: `parts` are `[name, value]`, or `[null, record, site]`. */
function $spread(parts) {
  let to = null;
  let values = [];
  const set = (name, v) => {
    const step = extended(to, name);
    to = step.to;
    values.splice(step.at, step.has ? 1 : 0, v);
  };
  for (const [name, v, site] of parts) {
    if (name === null && !(v instanceof $Rec))
      throw trap("type-mismatch", `Only a record can be spread, got ${show(v)}`, site);
    if (to === null) {
      to = name === null ? v.constructor : $shape();
      if (name === null) {
        values = v.names.map((x) => v["$" + x]);
        continue;
      }
    }
    if (name !== null) set(name, v);
    else for (const x of v.names) set(x, v["$" + x]);
  }
  return new to(...values, 0);
}
/** The fields of record `r` that a pattern does not name. */
const $rest = (r, named) =>
  recordOf(r.names.filter((x) => !named.includes(x)).map((x) => [x, r["$" + x]]));

function $tag(v, tag, n) {
  return v instanceof $V && v.k.tag === tag && v.k.n === n;
}

// --- integers ------------------------------------------------------------------------------------

/** A BigInt as an Int. */
const $int = (b) => (b >= -9007199254740991n && b <= 9007199254740991n ? Number(b) : b);

function numbers(op, a, b, site) {
  if ($isInt(a) && $isInt(b)) {
    const x = BigInt(a);
    const y = BigInt(b);
    switch (op) {
      case "+":
        return $int(x + y);
      case "-":
        return $int(x - y);
      case "*":
        return $int(x * y);
    }
    if (y === 0n) throw trap("division-by-zero", `Division by zero in ${op}`, site);
    return $int(op === "/" ? x / y : x % y);
  }
  if (a instanceof $Float && b instanceof $Float && op !== "%") {
    if (op === "/" && b.v === 0) throw trap("division-by-zero", "Division by zero in /", site);
    const x = op === "+" ? a.v + b.v : op === "-" ? a.v - b.v : op === "*" ? a.v * b.v : a.v / b.v;
    if (!Number.isFinite(x)) throw trap("float-overflow", `${op} overflowed the Float range`, site);
    return new $Float(x);
  }
  if (a instanceof $Float && b instanceof $Float)
    throw trap("type-mismatch", "% expects Int operands", site);
  throw trap("type-mismatch", `${op} expects Int operands, got ${show(a)} and ${show(b)}`, site);
}

/**
 * Which of two strings comes first: negative, 0 or positive, by scalar value as in the runtime. JavaScript's own order is by
 * UTF-16 unit, which puts the pairs of the scalars past U+FFFF before U+E000 and up.
 */
function textOrder(a, b) {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const x = a.charCodeAt(i);
    const y = b.charCodeAt(i);
    if (x !== y)
      return (
        (x >= 0xd800 && x <= 0xdfff ? x + 0x10000 : x) -
        (y >= 0xd800 && y <= 0xdfff ? y + 0x10000 : y)
      );
  }
  return a.length - b.length;
}

// The program's own code adds, subtracts and compares small numbers itself, and calls these for the
// rest. They are properties so that an engine can tell that a call never happened.
const $ = {
  add: (a, b, site) => numbers("+", a, b, site),
  sub: (a, b, site) => numbers("-", a, b, site),
  mul: (a, b, site) => numbers("*", a, b, site),
  div: (a, b, site) => numbers("/", a, b, site),
  rem: (a, b, site) => numbers("%", a, b, site),
  lt(a, b, site) {
    if ($isInt(a) && $isInt(b)) return a < b;
    if (a instanceof $Float && b instanceof $Float) return a.v < b.v;
    if (typeof a === "string" && typeof b === "string") return textOrder(a, b) < 0;
    throw trap("type-mismatch", `< expects Int operands, got ${show(a)} and ${show(b)}`, site);
  },
  le(a, b, site) {
    if ($isInt(a) && $isInt(b)) return a <= b;
    if (a instanceof $Float && b instanceof $Float) return a.v <= b.v;
    if (typeof a === "string" && typeof b === "string") return textOrder(a, b) <= 0;
    throw trap("type-mismatch", `<= expects Int operands, got ${show(a)} and ${show(b)}`, site);
  },
  gt(a, b, site) {
    if ($isInt(a) && $isInt(b)) return a > b;
    if (a instanceof $Float && b instanceof $Float) return a.v > b.v;
    if (typeof a === "string" && typeof b === "string") return textOrder(a, b) > 0;
    throw trap("type-mismatch", `> expects Int operands, got ${show(a)} and ${show(b)}`, site);
  },
  ge(a, b, site) {
    if ($isInt(a) && $isInt(b)) return a >= b;
    if (a instanceof $Float && b instanceof $Float) return a.v >= b.v;
    if (typeof a === "string" && typeof b === "string") return textOrder(a, b) >= 0;
    throw trap("type-mismatch", `>= expects Int operands, got ${show(a)} and ${show(b)}`, site);
  },
  eq: (a, b, site) => equal(a, b, "==", site),
  neg(a, site) {
    if (typeof a === "number") return 0 - a;
    if (typeof a === "bigint") return $int(-a);
    if (a instanceof $Float) return new $Float(-a.v);
    throw trap("type-mismatch", `Cannot negate ${show(a)}`, site);
  },
  index: (list, i, site) => readIndex(list, i, site),
};

/** The fixed-width types (fixed.blood): bits, and whether signed. */
const FIXED = {
  Int8: 8,
  Int16: 16,
  Int32: 32,
  Int64: 64,
  UInt8: -8,
  UInt16: -16,
  UInt32: -32,
  UInt64: -64,
};
const lowest = (w) => (w < 0 ? 0n : -(1n << BigInt(w - 1)));
const highest = (w) => (w < 0 ? (1n << BigInt(-w)) - 1n : (1n << BigInt(w - 1)) - 1n);
const holds = (w, v) => v >= lowest(w) && v <= highest(w);
const wrapped = (w, b) => $int(w < 0 ? BigInt.asUintN(-w, b) : BigInt.asIntN(w, b));

function overflow(type, v, site) {
  const w = FIXED[type];
  return trap(
    "integer-overflow",
    `The result ${show(v)} does not fit ${type}, which holds ${lowest(w)} to ${highest(w)}`,
    site,
  );
}
/** The exact result `v` of an operator, which must fit `type`. */
function $fit(v, type, site) {
  if (!holds(FIXED[type], v)) throw overflow(type, v, site);
  return v;
}
/** The function `op` of integer type `type`. */
function $fixed(type, op, x, y, site) {
  for (const a of y === undefined ? [x] : [x, y]) {
    if (!$isInt(a))
      throw trap("type-mismatch", `${type}.${op} expects an integer, got ${show(a)}`, site);
  }
  const w = FIXED[type];
  if (w === undefined) return x;
  const held = (v) => (holds(w, v) ? $Some(v) : $NONE);
  if (Math.abs(w) <= 32 && typeof x === "number" && (y === undefined || typeof y === "number")) {
    // As 32-bit words, where that is the whole of it.
    const trim =
      w === 8
        ? (n) => (n << 24) >> 24
        : w === 16
          ? (n) => (n << 16) >> 16
          : w === 32
            ? (n) => n | 0
            : w === -8
              ? (n) => n & 255
              : w === -16
                ? (n) => n & 65535
                : (n) => n >>> 0;
    switch (op) {
      case "wrapping_add":
        return trim(x + y);
      case "wrapping_sub":
        return trim(x - y);
      case "wrapping_mul":
        return trim(Math.imul(x, y));
      case "bit_and":
        return trim(x & y);
      case "bit_or":
        return trim(x | y);
      case "bit_xor":
        return trim(x ^ y);
      case "bit_not":
        return trim(~x);
      case "shift_left":
        if (y >= 0 && y < Math.abs(w)) return trim(x << y);
        break;
      case "shift_right":
        if (y >= 0 && y < Math.abs(w)) return w < 0 ? x >>> y : x >> y;
        break;
    }
  }
  const a = BigInt(x);
  const b = y === undefined ? 0n : BigInt(y);
  switch (op) {
    case "from":
      if (holds(w, x)) return x;
      throw overflow(type, x, site);
    case "checked_from":
      return held(x);
    case "wrapping_from":
      return wrapped(w, a);
    case "wrapping_add":
      return wrapped(w, a + b);
    case "wrapping_sub":
      return wrapped(w, a - b);
    case "wrapping_mul":
      return wrapped(w, a * b);
    case "checked_add":
      return held($int(a + b));
    case "checked_sub":
      return held($int(a - b));
    case "checked_mul":
      return held($int(a * b));
    case "checked_div":
      return b === 0n ? $NONE : held($int(a / b));
    case "bit_and":
      return wrapped(w, a & b);
    case "bit_or":
      return wrapped(w, a | b);
    case "bit_xor":
      return wrapped(w, a ^ b);
    case "bit_not":
      return wrapped(w, ~a);
  }
  const bits = Math.abs(w);
  if (y < 0 || y >= bits)
    throw trap("invalid-shift", `${type}.${op} by ${y}: a count is 0 to ${bits - 1}`, site);
  return wrapped(w, op === "shift_left" ? a << b : a >> b);
}

// --- equality ------------------------------------------------------------------------------------

/** An inline machine is named `machine Effect`: its name as a program writes it, and with `machine` once. */
const written = (name) => (name.startsWith("machine ") ? name.slice(8) : name);
const theMachine = (name) => `machine ${written(name)}`;
/** One without a name is `impl Clock`, by its effect: the checker calls it `impl Clock#26`. */
const theImpl = (name) => (name.startsWith("impl ") ? name.replace(/#.*$/, "") : `impl ${name}`);

/** Whether `==` accepts the value: nothing in it is a function or the like. */
function comparable(root) {
  if (typeof root !== "object") return true;
  const work = [root];
  while (work.length > 0) {
    const v = work.pop();
    if (typeof v !== "object" || v === $U || v instanceof $Float || v instanceof $Range) continue;
    if (v instanceof $List) {
      for (const x of v.a) {
        if (typeof x === "object") work.push(x);
      }
    } else if (v instanceof $V) for (let i = 0; i < v.k.n; i++) work.push(v["_" + i]);
    else if (v instanceof $Tuple) for (let i = 0; i < v.size; i++) work.push(v["_" + i]);
    else if (v instanceof $Rec) for (const x of v.names) work.push(v["$" + x]);
    else return false;
  }
  return true;
}

function $same(a0, b0) {
  const work = [a0, b0];
  while (work.length > 0) {
    const b = work.pop();
    const a = work.pop();
    if (typeof a !== "object" || typeof b !== "object") {
      if (a !== b) return false;
    } else if (a instanceof $V) {
      if (!(b instanceof $V) || a.k !== b.k) return false;
      for (let i = 0; i < a.k.n; i++) work.push(a["_" + i], b["_" + i]);
    } else if (a instanceof $Tuple) {
      if (!(b instanceof $Tuple) || a.size !== b.size) return false;
      for (let i = 0; i < a.size; i++) work.push(a["_" + i], b["_" + i]);
    } else if (a instanceof $List) {
      if (!(b instanceof $List) || a.a.length !== b.a.length) return false;
      for (let i = 0; i < a.a.length; i++) {
        const x = a.a[i];
        const y = b.a[i];
        if (typeof x === "object") work.push(x, y);
        else if (x !== y) return false;
      }
    } else if (a instanceof $Float) {
      if (!(b instanceof $Float) || a.v !== b.v) return false;
    } else if (a instanceof $Range) {
      if (!(b instanceof $Range) || a._0 !== b._0 || a._1 !== b._1) return false;
    } else if (a instanceof $Rec) {
      if (!(b instanceof $Rec) || a.names !== b.names) return false;
      for (const x of a.names) work.push(a["$" + x], b["$" + x]);
    } else if (a !== b) return false;
  }
  return true;
}

function equal(a, b, op, site) {
  if (!comparable(a) || !comparable(b))
    throw trap("not-comparable", `Cannot compare ${show(a)} and ${show(b)} with ${op}`, site);
  return $same(a, b);
}
$.ne = (a, b, site) => !equal(a, b, "!=", site);

// --- printing ------------------------------------------------------------------------------------

/** A name as written: without its module and the `#` of a constructor no program can write. */
function sourceName(name) {
  const from = name.startsWith("#") ? 1 : 0;
  const to = name.indexOf("@");
  return name.slice(from, to < from ? undefined : to);
}

/** The shortest digits that read back, always with a fraction or an exponent. */
function showFloat(x) {
  if (Number.isNaN(x)) return "NaN";
  if (!Number.isFinite(x)) return x > 0 ? "inf" : "-inf";
  if (x === 0) return Object.is(x, -0) ? "-0.0" : "0.0";
  const abs = Math.abs(x);
  if (abs >= 1e-4 && abs < 1e16) {
    const text = roundedUp(String(x), x);
    return text.includes(".") ? text : text + ".0";
  }
  const [digits, exponent] = x.toExponential().split("e");
  return `${roundedUp(digits, x, Number(exponent))}e${Number(exponent)}`;
}
/**
 * `text`, the shortest digits of `x` over 10 ** `exponent`. Where `x` is exactly halfway between two numbers as short,
 * JavaScript takes the even one and Telos the larger.
 */
function roundedUp(text, x, exponent = 0) {
  const digits = text.replace(/^-?[0.]*|\./g, "");
  // Fewer digits are too coarse for both to read back as `x`.
  if (digits.length < 14 || text.endsWith("9")) return text;
  const at = text.indexOf(".");
  // The digit after the last of `text` counts 10 ** p.
  const p = exponent - (at < 0 ? 0 : text.length - at - 1) - 1;
  if (p > 24 || p < -60) return text;
  let a = BigInt(digits) * 10n + 5n;
  let [b, e] = parts(Math.abs(x));
  if (p >= 0) a *= 10n ** BigInt(p);
  else b *= 10n ** BigInt(-p);
  if (e >= 0) b <<= BigInt(e);
  else a <<= BigInt(-e);
  return a === b ? text.slice(0, -1) + (Number(text.at(-1)) + 1) : text;
}
/** A finite number above zero as `m * 2 ** e`. */
function parts(x) {
  const bits = new BigUint64Array(new Float64Array([x]).buffer)[0];
  const field = Number(bits >> 52n);
  const m = bits & 0xfffffffffffffn;
  return field === 0 ? [m, -1074] : [m | 0x10000000000000n, field - 1075];
}

/** A piece of text among the values still to print. */
class Text {
  constructor(text) {
    this.text = text;
  }
}

/**
 * The text of `root`. `part` gives that of a value that holds no others. For one that does, it calls
 * `put(open, items, close, names)` and gives "".
 */
function textOf(root, part) {
  let out = "";
  const work = [root];
  const put = (open, items, close, names) => {
    out += open;
    work.push(new Text(close));
    for (let i = items.length - 1; i >= 0; i--) {
      work.push(items[i]);
      const before = (i > 0 ? ", " : "") + (names === undefined ? "" : `${names[i]}: `);
      if (before !== "") work.push(new Text(before));
    }
    return "";
  };
  while (work.length > 0) {
    const v = work.pop();
    const text = v instanceof Text ? v.text : part(v, put);
    out += text;
  }
  return out;
}
const show = (root) => textOf(root, showPart);
function showPart(v, put) {
  const fields = (n) => Array.from({ length: n }, (_, i) => v["_" + i]);
  if (typeof v === "string") return quote(v);
  if (typeof v !== "object") return String(v);
  if (v === $U) return "()";
  if (v instanceof $V)
    return v.k.n > 0 ? put(`${sourceName(v.k.tag)}(`, fields(v.k.n), ")") : sourceName(v.k.tag);
  if (v instanceof $Tuple) return put("(", fields(v.size), ")");
  if (v instanceof $List) return put("[", v.a, "]");
  if (v instanceof $Rec) {
    if (v.names.length === 0) return "{}";
    const values = v.names.map((name) => v["$" + name]);
    return put("{ ", values, " }", v.names);
  }
  if (v instanceof $Float) return showFloat(v.v);
  if (v instanceof $Range) return `${v._0}..${v._1}`;
  if (v instanceof $Stepped) return `Range.by(${v._0}..${v._1}, ${v._2})`;
  if (v instanceof $Scalars) return `String.scalars(${quote(v._0)})`;
  if (v instanceof $Fn) return v.name === "" ? "<closure>" : `<fn ${sourceName(v.name)}>`;
  if (v instanceof $Partial) return "<partial>";
  if (v instanceof Ctor) return `<constructor ${sourceName(v.tag)}>`;
  if (v instanceof Builtin) return `<fn ${v.name}>`;
  if (v instanceof Effect) return `<effect ${v.name}>`;
  if (v instanceof Def) return `<${theImpl(written(v.name))}>`;
  if (v instanceof Config) return `<${theImpl(written(v.def.name))}>`;
  if (v instanceof Installation) return `<installation ${written(v.def.name)}>`;
  if (v instanceof Cell) return "<recursive evidence>";
  if (v instanceof Resume) return "<resume>";
  if (v instanceof OpRef) return `<op constructor ${v.effect.name}.${v.effect.ops[v.op].name}>`;
  if (v instanceof Request)
    return put(`<request ${v.effect.name}.${v.effect.ops[v.op].name}(`, v.args, ")>");
  return "<internal object>";
}

/** `JSON.stringify` of a string, as the runtime writes one. */
const quote = (s) => JSON.stringify(s);
/** How an interpolated value displays. */
const $text = (v) => (typeof v === "string" ? v : typeof v === "number" ? "" + v : show(v));

// --- lists, records and loops --------------------------------------------------------------------

function position(i, n) {
  return typeof i === "number" && i >= 0 && i < n ? i : n;
}
function readIndex(list, i, site) {
  if (!(list instanceof $List))
    throw trap("type-mismatch", `Cannot index ${show(list)}; only a List is indexable`, site);
  return list.a[checked(list, i, site)];
}
function checked(list, i, site) {
  if (!$isInt(i)) throw trap("type-mismatch", `A list index must be an Int, got ${show(i)}`, site);
  const n = list.a.length;
  const p = position(i, n);
  if (p === n)
    throw trap("index-out-of-range", `Index ${i} is out of range for a list of length ${n}`, site);
  return p;
}
function $field(r, name, site) {
  if (!(r instanceof $Rec))
    throw trap("type-mismatch", `Cannot read .${name} from ${show(r)}`, site);
  const v = r["$" + name];
  if (v === undefined) throw trap("type-mismatch", `${show(r)} has no field ${name}`, site);
  return v;
}
/** `r?.name`. */
function $optField(r, name, site) {
  if (!isOption(r)) throw trap("type-mismatch", `?. expects an option, got ${show(r)}`, site);
  if (r === $NONE) return $NONE;
  const x = $field(r._0, name, site);
  return isOption(x) ? x : $Some(x);
}
const notOption = (what, v, site) =>
  trap("type-mismatch", `${what} expects an option, got ${show(v)}`, site);

/** `v` is no `Some`: true if it is `None`. */
const $none = (v, what, site) => {
  if (v === $NONE) return true;
  throw notOption(what, v, site);
};
/** The error of an `Err` that `!` propagates. */
function $unwrap(v, site) {
  if (isVariantOf(v, $ERR)) return v._0;
  throw trap("propagate-non-result", `! expects a Result, got ${show(v)}`, site);
}
/** `Err(v)` as a program writes it. */
function $err(v, site) {
  if (!$isErr(v)) throw trap("err-operand", "Err expects a declared error", site);
  return $Err(v);
}
function $range(a, b, site) {
  if (!$isInt(a) || !$isInt(b)) {
    const got = a instanceof $Float && b instanceof $Float ? "" : `, got ${show(a)} and ${show(b)}`;
    throw trap("type-mismatch", `.. expects Int operands${got}`, site);
  }
  return new $Range(a, b);
}
/** Whether `v` describes operation `op` of `effect` with `n` arguments. */
const $asks = (v, effect, op, n) =>
  v instanceof Request &&
  v.effect.name === effect &&
  v.effect.ops[v.op].name === op &&
  v.args.length === n;
const $noMatch = (v, what, site) =>
  trap(
    "non-exhaustive",
    `Defect: ${what === "match" ? `no match arm covers ${show(v)}` : `the ${what} pattern does not match ${show(v)}`}`,
    site,
  );
const $noCompletion = (name, v, site) =>
  trap("no-clause", `The completion clause of ${theImpl(name)} does not match ${show(v)}`, site);
const $immutable = (name, site) =>
  trap("immutable-assign", `Cannot assign to immutable binding ${name}`, site);
/** `v` where `what` takes a Bool. */
function $notBool(v, what, site) {
  throw trap(
    "type-mismatch",
    what === "&&" || what === "||"
      ? `${what} expects Bool operands`
      : `${what} must be a Bool, got ${show(v)}`,
    site,
  );
}
/** What a checked program does not come to. */
const $unknown = (what, name, site) =>
  what === "name" || what === "variable"
    ? trap("unknown-name", `Unknown ${what} ${name}`, site)
    : internal(`no ${what} here`);

/** The place `root path = value`: `path` holds field names and, as `[index, site]`, positions. Gives the root's new value. */
function $place(root, token, path, value, site) {
  const at = [];
  $at(root, path, site, at);
  const own = (c) =>
    c.t === token ? c : c instanceof $List ? new $List(c.a.slice(), token) : copyRecord(c, token);
  const result = own(root);
  let c = result;
  for (let j = 0; ; j++) {
    const into = c instanceof $List ? c.a : c;
    if (j === at.length - 1) {
      into[at[j]] = value;
      return result;
    }
    c = into[at[j]] = own(into[at[j]]);
  }
}
/** What the place holds. `at` gets the key of each step. */
function $at(root, path, site, at) {
  let cur = root;
  for (const step of path) {
    if (typeof step === "string") {
      $field(cur, step, site);
      at.push("$" + step);
      cur = cur["$" + step];
    } else {
      if (!(cur instanceof $List))
        throw trap("type-mismatch", `Cannot index ${show(cur)}; only a List is indexable`, step[1]);
      const p = checked(cur, step[0], step[1]);
      at.push(p);
      cur = cur.a[p];
    }
  }
  return cur;
}
/** Check that `parts`, each value and the place of a spread one or -1, make a list within the limit. */
function checkJoined(parts, site) {
  let total = 0;
  for (let i = 0; i < parts.length; i += 2) {
    const v = parts[i];
    if (parts[i + 1] < 0) total++;
    else if (v instanceof $List) total += v.a.length;
    else
      throw trap(
        "type-mismatch",
        `Only a List can be spread into a list, got ${show(v)}`,
        parts[i + 1],
      );
  }
  if (total > $most)
    throw trap(
      "list-limit",
      `A list of ${total} items exceeds the run's limit of ${$most} list items`,
      site,
    );
}
/** Add the items of `parts` from number `i` on to `into`, which one of them may be. */
function addParts(into, parts, i) {
  for (; i < parts.length; i += 2) {
    const v = parts[i];
    if (parts[i + 1] < 0) into.push(v);
    else for (let j = 0, n = v.a.length; j < n; j++) into.push(v.a[j]);
  }
  return into;
}
/** `[parts...]`, where some are spread. */
function $join(parts, site) {
  checkJoined(parts, site);
  return new $List(itemsOf(parts), 0);
}
const itemsOf = (parts) =>
  parts[1] < 0 ? addParts([], parts, 0) : parts[0].a.concat(addParts([], parts, 2));
/**
 * `place = [..place, more...]` in the binding `b`; `parts[0]` is what the place held. `was`: the binding's value, its
 * token, and the one it had while the other parts were evaluated, which could change it (data.blood, commit_growth).
 */
function $grow(b, was, path, parts, site, node) {
  checkJoined(parts, node);
  const old = parts[0];
  const cur = path === null ? b.v : $at(b.v, path, site, []);
  let token = b.t;
  if (was !== null) token = token === was[2] && b.v === was[0] ? was[1] : 0;
  const own = token > $loans && cur === old && old.t === token;
  if (token <= $loans || cur !== old) token = ++$tokens;
  b.t = token;
  if (own) addParts(old.a, parts, 2);
  const list = own ? old : new $List(itemsOf(parts), token);
  b.v = path === null ? list : $place(b.v, token, path, list, site);
  return b;
}
/** What `..` stands for in a pattern that matched the list `v`. */
const $slice = (v, before, after) =>
  before + after === 0 ? v : new $List(v.a.slice(before, v.a.length - after), 0);
const copyRecord = (r, token) => new r.constructor(...r.names.map((x) => r["$" + x]), token);
/** An edit token still good, or a new one. */
const $token = (t) => (t > $loans ? t : ++$tokens);
/** The last edit token given, and the last that no longer counts. */
let $tokens = 0;
let $loans = 0;
/** The most items that the run lets a list have. */
let $most = Infinity;
/**
 * Whether what `v`, a part read out of a list or record, holds could change with a place there, so that whoever keeps `v` ends the
 * right to edit in place. Only a list or record with a token that still counts could, also in what `List.get` answers (fast.blood,
 * `token_on`).
 */
const $keeps = (v) => {
  const held = v instanceof $V1 ? v._0 : v;
  return (held instanceof $List || held instanceof $Rec) && held.t > $loans;
};

/** What a `for` counts with: the items of a `list`, the `text`, or the numbers from `next` to `last`. */
class Walk {
  constructor(list, text, next, last, step) {
    this.list = list;
    this.text = text;
    this.next = next;
    this.last = last;
    this.step = step;
  }
}
function $for(v, site) {
  if (v instanceof $List) return new Walk(v.a, null, 0, v.a.length - 1, 1);
  if (v instanceof $Range) return new Walk(null, null, v._0, v._1, 1);
  if (v instanceof $Stepped) return new Walk(null, null, v._0, v._1, v._2);
  if (v instanceof $Scalars) return new Walk(null, v._0, 0, 0, 0);
  if (v instanceof $V && v.k.tag === "#reversed") {
    const d = descending(v._0);
    return new Walk(null, null, d.start, d.bound, d.step);
  }
  const text = show(v);
  if (typeof v === "string") {
    throw trap(
      "type-mismatch",
      `for cannot traverse the String ${text}: it could mean bytes, Unicode scalar values or grapheme clusters. Write String.scalars(text) for its scalar values`,
      site,
    );
  }
  throw trap(
    "type-mismatch",
    `for expects a List, a Range, a Range.by or reversed view, or String.scalars(text), got ${text}`,
    site,
  );
}
/** The next item of a walk, or `$S` at its end. */
function $next(w) {
  const at = w.next;
  if (w.list !== null) {
    if (at > w.last) return $S;
    w.next = at + 1;
    return w.list[at];
  }
  if (w.text !== null) {
    if (at >= w.text.length) return $S;
    const c = w.text.codePointAt(at);
    w.next = at + (c > 0xffff ? 2 : 1);
    return w.text.slice(at, w.next);
  }
  if (w.step < 0 ? at < w.last : at > w.last) return $S;
  w.next = add(at, w.step);
  return at;
}
function add(a, b) {
  const t = typeof a === "number" && typeof b === "number" ? a + b : NaN;
  return t <= LIMIT && t >= -LIMIT ? t : numbers("+", a, b, -1);
}
/** The answer of `Iterate.Next`: the pair in its `Some`, or null. */
function $stepped(answer, site) {
  if (answer instanceof $V) {
    if (answer.k.tag === "None") return null;
    if (answer.k.tag === "Some" && answer._0 instanceof $Tuple && answer._0.size === 2)
      return answer._0;
  }
  throw trap(
    "type-mismatch",
    `Iterate.Next must answer (item, state)? but answered ${show(answer)}`,
    site,
  );
}

// The standard traversals (data.blood). A state of a text counts UTF-8 bytes, as programs can see it.

function descending(source) {
  const [first, last] = [BigInt(source._0), BigInt(source._1)];
  const step = source instanceof $Range ? 1n : BigInt(source._2);
  const start = last < first ? last : first + ((last - first) / step) * step;
  return { start: $int(start), bound: source._0, step: $int(-step) };
}
const isCounted = (v) => v instanceof $Range || v instanceof $Stepped;
const notSource = (v, site) =>
  trap("type-mismatch", `not a standard traversal source: ${show(v)}`, site);
const notReversible = (v, site) =>
  trap(
    "type-mismatch",
    `reversed expects a list, a Range or a Range.by view, got ${show(v)}`,
    site,
  );

function traversalStart(source, site) {
  if (source instanceof $List || source instanceof $Scalars) return 0;
  if (isCounted(source)) return source._0;
  throw notSource(source, site);
}
function traversalStep(source, state, site) {
  if (!$isInt(state))
    throw trap("type-mismatch", `a traversal state must be an Int, got ${show(state)}`, site);
  if (source instanceof $List) {
    const p = position(state, source.a.length);
    return p === source.a.length ? $NONE : $Some(new $T2(source.a[p], state + 1));
  }
  if (isCounted(source)) {
    if (source._1 < state) return $NONE;
    return $Some(new $T2(state, add(state, source instanceof $Range ? 1 : source._2)));
  }
  if (source instanceof $Scalars) {
    const at = unitAt(source._0, state);
    if (at < 0 || at >= source._0.length) return $NONE;
    const c = source._0.codePointAt(at);
    const bytes = c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    lastUnit = at + (c > 0xffff ? 2 : 1);
    lastByte = state + bytes;
    return $Some(new $T2(String.fromCodePoint(c), lastByte));
  }
  throw notSource(source, site);
}
let lastText = "";
let lastByte = 0;
let lastUnit = 0;
/** Where in `text` the UTF-8 byte `byte` is; -1 inside a character. */
function unitAt(text, byte) {
  if (text !== lastText || byte < lastByte) {
    lastText = text;
    lastByte = 0;
    lastUnit = 0;
  }
  while (lastByte < byte && lastUnit < text.length) {
    const c = text.codePointAt(lastUnit);
    lastByte += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    lastUnit += c > 0xffff ? 2 : 1;
  }
  return lastByte === byte ? lastUnit : -1;
}
function reverseStart(source, site) {
  if (source instanceof $List) return source.a.length - 1;
  if (!isCounted(source)) throw notReversible(source, site);
  const d = descending(source);
  return d.start < d.bound ? add(d.bound, -1) : d.start;
}
function reverseStep(source, state, site) {
  if (!$isInt(state))
    throw trap("type-mismatch", `a traversal state must be an Int, got ${show(state)}`, site);
  if (source instanceof $List) {
    const p = position(state, source.a.length);
    return p === source.a.length ? $NONE : $Some(new $T2(source.a[p], state - 1));
  }
  if (!isCounted(source)) throw notReversible(source, site);
  const d = descending(source);
  return state < d.bound ? $NONE : $Some(new $T2(state, add(state, d.step)));
}

// --- the state of a run (state.blood) -------------------------------------------------------------

// The kinds of frames. A unit is a function or a body; its frame is made by `$keep`.
const FUN = 1;
const BODY = 2;
const SETUP = 10;
const REBIND = 11;
const OWNER = 12;
const PROMPT = 13;
const CLAUSE = 14;
const COMPLETION = 15;
const EACH = 20;
const BOUNDARY = 21;
const ACQUIRE = 22;
const BRACKET = 23;
const RELEASE = 24;
const UNWOUND = 25;
const TASK_SCOPE = 26;
const TASK_BASE = 27;
const TASK_START = 28;
const ACTOR = 29;
const ACTOR_START = 30;
const ACTOR_SERVE = 31;
const ACTOR_REPLY = 32;
const ACTOR_CALL = 33;
const WAIT = 34;
const WAIT_MAP = 35;
const isUnit = (f) => f.kind <= BODY;
const isHandling = (f) => f.kind >= SETUP && f.kind <= COMPLETION;

// What the run does next.
const RUN = 0; // the unit on top of the stack
const RETURN = 1; // give `val` to the top frame
const FAIL = 2; // unwind the expected error `val`
const TRANSFER = 3; // unwind `t_kind`, `t_val`, `t_id`
const STOPPED = 4;
const ACT = 5; // `act`

const TR_RETURN = 2;
const TR_EXIT = 3;
const TR_DISCARD = 4;
const TR_CANCEL = 5;
const TR_DEFECT = 6;
const TR_SCOPE = 7;
const TR_LOOP = 8;

// Why a function returned `$S`.
const SIG_ACT = 0; // `act` is to be done on the whole stack
const SIG_ERROR = 1; // it returned the `error` value `val`
const SIG_MODE = 2; // `mode` says it: a body raised an error or left early
const SIG_RAISE = 3; // the expected error `val` is raised where the function waited

/** How many JavaScript calls deep the program goes before its frames move to the heap. */
const DEEP = 600;
let $D = DEEP;
/** The steps left before the run pauses, where the program counts them: a call or a turn of a loop is one. */
let $F = Infinity;

/** A runtime defect. */
class Trap {
  constructor(phase, code, message, site) {
    this.phase = phase;
    this.code = code;
    this.message = message;
    this.site = site;
  }
}
const trap = (code, message, site) => new Trap("runtime", code, message, site);
const internal = (message) => trap("internal", `Internal error: ${message}`, -1);

/** The run that is going on. */
let M = null;

class Run {
  constructor(limits) {
    this.max_frames = limits.maxFrames ?? 2097152;
    this.max_items = limits.maxListItems ?? 16777216;
    this.mode = STOPPED;
    /** What starts the run, until it has. */
    this.entry = null;
    this.val = $U;
    /** The top frame; each has the one below it in `b`. */
    this.k = null;
    this.depth = 0;
    /** The handler context, a chain of links, and the innermost prompt on the stack. */
    this.ctx = null;
    this.prompt = null;
    this.t_kind = 0;
    this.t_val = $U;
    this.t_id = 0;
    /** The anchor of the frame where a transfer or an error looks for its target; what is above is left on the way. */
    this.t_to = null;
    this.sig = 0;
    this.act = null;
    /** The frames of the functions that returned `$S`, innermost first. */
    this.frames = [];
    this.boundaries = 0;
    this.pending = null;
    this.cancel_requested = false;
    this.cancelled = false;
    this.paused = false;
    this.causes = [];
    this.defect = null;
    this.defects = [];
    this.sched = null;
    this.trace = null;
  }
}

/** Return `$S`: `act` is done once the stack is whole. */
function wait(act) {
  M.sig = SIG_ACT;
  M.act = act;
  return $S;
}
/** The function returned `v`, which can be an `error` value. */
function $ret(v) {
  if (!$isErr(v)) return v;
  M.sig = SIG_ERROR;
  M.val = v;
  return $S;
}
// After `$S` from a call: whether it returned an `error` value, or that or a raised error came; and what it is.
const $gave = () => M.sig === SIG_ERROR;
const $caught = () => M.sig === SIG_ERROR || M.sig === SIG_RAISE;
const $val = () => M.val;
/** After `$S` from a call in tail position of a function: the caller would have caught that value as an error. */
function $tail() {
  if ($caught()) return $Err(M.val);
  if (M.sig === SIG_ACT) M.frames[M.frames.length - 1].forward = true;
  return $S;
}
/** The same for a body, which lets it pass. */
const $tailBody = () => ($caught() ? $fail(M.val, null) : $S);
/** Whether calling `f` calls a function of the program. */
function $isUnit(f) {
  while (f instanceof $Partial) f = f.f;
  return f instanceof $Fn;
}
/**
 * Keep the frame of a function that got `$S` at place `pc`, unless that was an error, which it fails with. `around`:
 * the anchor of the unit around a `given` body.
 */
function $keep(kind, u, pc, v, anchor, around = null) {
  if (M.sig === SIG_ACT) {
    M.frames.push({ kind, b: null, u, pc, v, anchor, capture: undefined, forward: false });
    return $S;
  }
  if (!$caught()) return $S;
  return kind === FUN ? $Err(M.val) : $fail(M.val, around);
}
/** The stack is too deep for JavaScript: go on from the heap. */
function $deep(kind, u, v) {
  if ($F < 0) $tick();
  else wait(go);
  return $keep(kind, u, 0, v, null);
}
const go = () => {
  M.mode = RUN;
};
/** The steps are used up: give control back to the host. */
const $tick = () => wait(rest);
const rest = () => {
  M.mode = RUN;
  M.paused = true;
};
/** An expected error leaves a body. It is caught by the code around the body in the source: the frame of `anchor`. */
function $fail(e, anchor) {
  M.sig = SIG_MODE;
  M.mode = FAIL;
  M.val = e;
  M.t_to = anchor;
  return $S;
}
/** `return v` in a body, from the function of `anchor`; null: from the one that installed what it belongs to. */
function $return(v, anchor) {
  M.sig = SIG_MODE;
  transfer(TR_RETURN, v, 0);
  M.t_to = anchor;
  return $S;
}
/** `break` or `continue` in a body: the frame of `anchor` goes on at `pc` with `v`. */
function $jump(anchor, pc, v) {
  M.sig = SIG_MODE;
  transfer(TR_LOOP, v, pc);
  M.t_to = anchor;
  return $S;
}

function push(f) {
  f.b = M.k;
  M.k = f;
  M.depth++;
}
function pop() {
  const f = M.k;
  M.k = f.b;
  M.depth--;
  return f;
}
function give(v) {
  M.mode = RETURN;
  M.val = v;
}
function failWith(e) {
  M.mode = FAIL;
  M.val = e;
  M.t_to = null;
}
/** Give `v`, unless it is an `error` value where that is not a value: then fail with it. */
function giveChecked(v, capture) {
  M.val = v;
  M.mode = !capture && $isErr(v) ? FAIL : RETURN;
  if (M.mode === FAIL) M.t_to = null;
}
function transfer(kind, v, id) {
  M.mode = TRANSFER;
  M.t_kind = kind;
  M.t_val = v;
  M.t_id = id;
  M.t_to = null;
}

/** Put `frames` on the stack, the outermost of which is the last. */
function place(frames) {
  for (let i = frames.length; i-- > 0;) {
    const f = frames[i];
    if (f instanceof Opened) f.place();
    else push(f);
  }
  frames.length = 0;
}
/** Take what a function called on the whole stack came to. `capture`: an `error` value is a value there. */
function settle(r, capture, forward) {
  if (r !== $S) return give(r);
  if (M.sig === SIG_MODE) return;
  if (M.sig === SIG_ERROR) {
    if (forward) return give($Err(M.val));
    return capture ? give(M.val) : failWith(M.val);
  }
  const frames = M.frames;
  let i = frames.length;
  if (i > 0) {
    frames[i - 1].capture = capture;
    if (forward) frames[i - 1].forward = true;
    place(frames);
    if (M.depth > M.max_frames)
      throw trap(
        "frame-limit",
        `Recursion too deep: the run exceeded its limit of ${M.max_frames} frames`,
        -1,
      );
  }
  // From `burst`, so that one act that leads to the next doesn't nest here.
  M.mode = ACT;
}
/**
 * Go on with the unit on top of the stack: `how` is 0 to give it `v`, `SIG_RAISE` to raise the expected error `v`
 * where it waits, and `SIG_ERROR` for an `error` value that it got.
 */
function enter(v, how) {
  for (;;) {
    const f = pop();
    if (how !== 0) {
      M.sig = how;
      M.val = v;
      v = $S;
    }
    const r = f.u(f, v);
    if (f.kind === BODY) return settle(r, false, false);
    if (r !== $S || M.sig !== SIG_ERROR || f.capture !== undefined || f.forward)
      return settle(r, f.capture, f.forward);
    // The function below, which called it, knows whether that is a value.
    v = M.val;
    how = SIG_ERROR;
  }
}

// --- running (machine.blood) ----------------------------------------------------------------------

const PAUSED = 0;
const DONE = 1;
const SUSPENDED = 2;
const CANCELLED = 3;
const FAILED = 4;

/** Go on until the run ends, waits on the host, or has used up its steps. */
function drive() {
  if (M.pending !== null && M.sched === null) return SUSPENDED;
  for (;;) {
    try {
      return burst();
    } catch (e) {
      if (!(e instanceof Trap)) throw e;
      place(M.frames);
      M.defect = e;
      if (!unwindsDefect(e)) {
        //#if new Sched
        keepPrimary();
        //#end
        return FAILED;
      }
      // A defect inside cleanup scopes unwinds them first.
      M.defect = null;
      M.defects.push(e);
      transfer(TR_DEFECT, $U, M.defects.length - 1);
    }
  }
}

function burst() {
  for (;;) {
    switch (M.mode) {
      case RUN:
        if (M.entry !== null) {
          const start = M.entry;
          M.entry = null;
          start();
        } else enter($U, 0);
        break;
      case RETURN: {
        const f = M.k;
        if (f === null) {
          //#if new Sched
          if (M.sched !== null && M.sched.failing !== null) {
            const d = M.sched.failing;
            M.sched.failing = null;
            throw M.defects[d];
          }
          //#end
          return M.cancelled ? CANCELLED : DONE;
        }
        if (isUnit(f)) enter(M.val, 0);
        else if (f.kind >= EACH) resumeBuiltin(f);
        else resumeHandler(f);
        break;
      }
      case FAIL:
        unwind();
        break;
      case TRANSFER:
        leave();
        break;
      case ACT:
        M.mode = STOPPED;
        M.act();
        break;
      default:
        if (!betweenTurns()) throw internal("the run has ended");
        //#if new Sched
        if (!switchTask() && !abandoned()) {
          if (M.sched.host.length > 0) return SUSPENDED;
          const dead = trap(
            "control",
            "Deadlock: every task waits, and none waits on the host",
            -1,
          );
          // Even a release waits.
          if (M.sched.root.cancel !== CN_NONE) throw dead;
          // Everything held is released first, as for any defect.
          M.defects.push(dead);
          failTasks(M.defects.length - 1);
        }
      //#end
    }
    if (M.pending !== null) {
      if (M.sched === null) return SUSPENDED;
      //#if new Sched
      suspendTask();
      //#end
    }
    if (M.paused || (M.trace !== null && M.trace.events.length > 0)) {
      M.paused = false;
      return PAUSED;
    }
  }
}

/** Whether a raised defect unwinds the run to run its cleanup. */
function unwindsDefect(e) {
  if (e.code === "internal") return false;
  for (let f = M.k; f !== null; f = f.b) {
    if (
      f.kind === BRACKET ||
      f.kind === RELEASE ||
      f.kind === TASK_SCOPE ||
      f.kind === TASK_BASE ||
      isHandling(f)
    )
      return true;
  }
  return false;
}

/** Unwind the expected error `val` to the nearest completion boundary around it in the source. */
function unwind() {
  while (M.k !== null) {
    const f = M.k;
    if (isUnit(f)) {
      if (M.t_to !== null) {
        if (f.anchor === M.t_to) M.t_to = null;
        else {
          pop();
          continue;
        }
      }
      return enter(M.val, SIG_RAISE);
    }
    //#if kind BRACKET
    if (f.kind === BRACKET) return leaveBracket({ kind: NX_FAIL, a: M.val, b: M.t_to });
    //#end
    //#if kind TASK_SCOPE
    if (f.kind === TASK_SCOPE) {
      pop();
      return closeTasks(f.scope, { kind: NX_FAIL, a: M.val, b: M.t_to });
    }
    //#end
    //#if kind ACTOR
    if (f.kind === ACTOR) return leaveActor({ kind: NX_FAIL, a: M.val, b: M.t_to });
    //#end
    //#if kind SETUP | kind REBIND | kind OWNER | kind PROMPT | kind CLAUSE | kind COMPLETION
    if (isHandling(f)) {
      if (unwindHandler(f)) return;
      continue;
    }
    //#end
    pop();
    //#if kind TASK_BASE
    // An actor's setup failed on its owner task: the owner's exit.
    if (f.kind === TASK_BASE) return exitTask($Err(M.val));
    //#end
    //#if kind ACQUIRE | kind RELEASE
    if ((f.kind === ACQUIRE || f.kind === RELEASE) && endMask()) return;
    //#end
  }
  throw internal("an expected error escaped its function");
}

/** Unwind the control transfer to its target, ending the installations it leaves. */
function leave() {
  while (M.k !== null) {
    const f = M.k;
    const t = M.t_kind;
    if (M.t_to !== null && f.anchor === M.t_to && isUnit(f)) {
      M.t_to = null;
      if (t === TR_LOOP) {
        f.pc = M.t_id;
        return enter(M.t_val, 0);
      }
    }
    //#if kind UNWOUND
    if (f.kind === UNWOUND && t === TR_DISCARD) {
      pop();
      return proceed(f.next);
    }
    //#end
    //#if kind TASK_SCOPE | kind ACTOR
    // A defect that waited here for tasks to end stays the outcome when a cancellation overtakes it.
    if (
      t === TR_CANCEL &&
      ((f.kind === TASK_SCOPE && f.closing) || (f.kind === ACTOR && f.phase === PH_CLOSING))
    ) {
      const n = f.next;
      if (n.kind === NX_TRANSFER && n.a === TR_DEFECT) {
        transfer(TR_DEFECT, n.b, n.c);
        continue;
      }
    }
    //#end
    //#if kind BRACKET
    if (f.kind === BRACKET) return leaveBracket(going());
    //#end
    //#if kind TASK_SCOPE
    if (f.kind === TASK_SCOPE) {
      pop();
      // The child's failure is the scope's result, whatever the callback would have given.
      if (t === TR_SCOPE && f.scope === M.t_id)
        return closeTasks(f.scope, { kind: NX_VALUE, a: $U });
      return closeTasks(f.scope, going());
    }
    //#end
    //#if kind ACTOR
    if (f.kind === ACTOR) return leaveActor(going());
    //#end
    //#if kind TASK_BASE
    if (f.kind === TASK_BASE) {
      pop();
      if (t === TR_CANCEL) return endTask(EX_CANCELLED, $U);
      if (t === TR_DEFECT) {
        // A defect ends its task, then fails the whole run.
        const task = M.sched.current;
        if (M.trace !== null) traceLeft(task.span);
        task.span = 0;
        failTasks(M.t_id);
        return endTask(EX_CANCELLED, $U);
      }
      throw trap(
        "control",
        "A control transfer left a forked task: its target is in another task",
        -1,
      );
    }
    //#end
    //#if kind RELEASE
    if (f.kind === RELEASE) {
      pop();
      // A transfer out of a release supersedes where the release was going, except a cancellation and the first defect.
      const n = f.next;
      if (n.kind === NX_TRANSFER && n.a === TR_DEFECT) {
        if (t === TR_DEFECT) defectCause(M.t_id);
        transfer(n.a, n.b, n.c);
      } else if (n.kind === NX_TRANSFER && n.a === TR_CANCEL && t !== TR_DEFECT)
        transfer(TR_CANCEL, $U, 0);
      if (M.t_kind !== TR_DEFECT) endMask();
      continue;
    }
    //#end
    //#if kind ACQUIRE
    if (f.kind === ACQUIRE) {
      pop();
      if (t !== TR_DEFECT) endMask();
      continue;
    }
    //#end
    if (f.kind === FUN && t === TR_RETURN && M.t_to === null) {
      pop();
      const v = M.t_val;
      if (!$isErr(v) || f.capture) return give(v);
      if (f.forward) return give($Err(v));
      if (f.capture === undefined) return enter(v, SIG_ERROR);
      return failWith(v);
    }
    //#if kind CLAUSE
    // What a machine's clause returns is its transition.
    if (f.kind === CLAUSE && t === TR_RETURN && M.t_to === null && f.inst.def.machine)
      return giveChecked(M.t_val, false);
    //#end
    //#if kind BOUNDARY
    if (f.kind === BOUNDARY && t === TR_EXIT && f.id === M.t_id) {
      pop();
      return give(M.t_val);
    }
    //#end
    //#if kind SETUP | kind REBIND | kind OWNER | kind PROMPT | kind CLAUSE | kind COMPLETION
    if (isHandling(f)) {
      if (abandonHandler(f)) return;
      continue;
    }
    //#end
    pop();
  }
  const t = M.t_kind;
  if (t === TR_DEFECT) throw M.defects[M.t_id];
  if (t === TR_CANCEL) {
    M.cancelled = true;
    return give($U);
  }
  if (t === TR_EXIT) {
    throw trap(
      "control",
      "exit was called outside its boundary: the boundary has completed, or is suspended in a continuation the exit cannot reach",
      -1,
    );
  }
  throw internal("a control transfer has no target");
}

/** A defect as a secondary cause of the exit report. */
function defectCause(id) {
  M.causes.push(`${M.defects[id].code}: ${M.defects[id].message}`);
}

// --- functions of the prelude (builtins.blood) -----------------------------------------------------

/**
 * A function that the runtime implements. `id` is the number of a boundary, the slot of an effect, or the task or the scope
 * itself. `data`: a `Task.scope`, `Fork` or `bracket` whose callback gives data, also when that is an `Err` (§8.3.3).
 */
class Builtin {
  constructor(what, name, n, id, data) {
    this.what = what;
    this.name = name;
    this.n = n;
    this.id = id;
    this.data = data === true;
  }
}
const $b = {
  each: new Builtin("each", "List.each", 2),
  map: new Builtin("map", "List.map", 2),
  filled: new Builtin("filled", "List.filled", 2),
  get: new Builtin("get", "List.get", 2),
  length: new Builtin("length", "List.length", 1),
  by: new Builtin("by", "Range.by", 2),
  scalars: new Builtin("scalars", "String.scalars", 1),
  str_length: new Builtin("str_length", "String.length", 1),
  str_find: new Builtin("str_find", "String.find", 2),
  str_slice: new Builtin("str_slice", "String.slice", 3),
  str_split: new Builtin("str_split", "String.split", 2),
  str_join: new Builtin("str_join", "String.join", 2),
  float_from: new Builtin("float_from", "Float.from", 1),
  float_floor: new Builtin("float_floor", "Float.floor", 1),
  float_sqrt: new Builtin("float_sqrt", "Float.sqrt", 1),
  iterate_start: new Builtin("iterate_start", "iterate_start", 1),
  iterate_step: new Builtin("iterate_step", "iterate_step", 2),
  reverse_start: new Builtin("reverse_start", "reverse_start", 1),
  reverse_step: new Builtin("reverse_step", "reverse_step", 2),
  boundary: new Builtin("boundary", "boundary", 1),
  effect_perform: new Builtin("perform", "Effect.perform", 1, null),
  perform: new Builtin("perform", "Effect.perform", 1, "#perform"),
  bracket: new Builtin("bracket", "bracket", 3),
  data_bracket: new Builtin("bracket", "bracket", 3, null, true),
  caused_by: new Builtin("caused_by", "caused_by", 2),
  scope: new Builtin("scope", "Task.scope", 1),
  data_scope: new Builtin("scope", "Task.scope", 1, null, true),
  delegate: new Builtin("delegate", "Task.Delegate", 2, -1),
  fork: new Builtin("fork", "Task.Fork", 1, -1),
  data_fork: new Builtin("fork", "Task.Fork", 1, -1, true),
  actor: new Builtin("actor", "actor", 2),
  seconds: new Builtin("seconds", "seconds", 1),
};
/** The function `op` of an integer type, as a value. */
function $fixedFn(type, op, n) {
  const b = new Builtin("fixed", op, n);
  b.type = type;
  return b;
}

const arityOf = (f) =>
  f instanceof $Fn || f instanceof Builtin || f instanceof Ctor
    ? f.n
    : f instanceof $Partial
      ? f.holes
      : f instanceof Def
        ? f.params
        : f instanceof OpRef
          ? f.effect.ops[f.op].n
          : f instanceof Resume
            ? 1
            : -1;
/** Whether a callee takes `error` values as data. */
const $takes = (f) => f === $ERR || f === $b.caused_by;

/** A partial call: `args` holds `$HOLE` where one is left out. */
function $partial(f, args, site) {
  if (arityOf(f) !== args.length)
    throw trap("arity-mismatch", "Invalid partial application: account for every parameter", site);
  return new $Partial(f, args.filter((x) => x === $HOLE).length, args);
}

/** Call any value. Gives what a function gives: the value, or `$S`. `d` is how deep the JavaScript stack is. */
function $call(d, f, args, site, capture) {
  while (f instanceof $Partial) {
    if (args.length !== f.holes)
      throw trap(
        "arity-mismatch",
        `partial expects ${f.holes} argument(s), got ${args.length}`,
        site,
      );
    let next = 0;
    const given = args;
    args = f.args.map((x) => (x === $HOLE ? given[next++] : x));
    f = f.f;
  }
  if (f instanceof $Fn) {
    if (args.length !== f.n)
      throw trap(
        "arity-mismatch",
        `${f.name === "" ? "closure" : f.name} expects ${f.n} argument(s), got ${args.length}`,
        site,
      );
    return f.u(d, f, ...args);
  }
  if (f instanceof Ctor) return $ret(construct(f, args, site));
  if (f instanceof Builtin) return builtin(d, f, args, site, capture);
  //#if new Def
  if (f instanceof Def) {
    if (args.length !== f.params)
      throw trap("arity-mismatch", `${f.name} expects ${f.params} configuration argument(s)`, site);
    return new Config(f, args);
  }
  //#end
  //#if new OpRef
  if (f instanceof OpRef) {
    const op = f.effect.ops[f.op];
    if (args.length !== op.n)
      throw trap(
        "arity-mismatch",
        `${f.effect.name}.${op.name} expects ${op.n} argument(s), got ${args.length}`,
        site,
      );
    if (f.build) return new Request(f.effect, f.op, args);
    return ask(d, f.effect, f.op, f.target, args, site, capture);
  }
  //#end
  //#if new Resume
  if (f instanceof Resume) return wait(() => resumeKont(f, args, site, capture));
  //#end
  throw trap("not-callable", `${show(f)} is not callable`, site);
}
/** Call `f` on the whole stack. */
const call = (f, args, site, capture) => settle($call(0, f, args, site, capture), capture, false);

function construct(c, args, site) {
  if (args.length !== c.n)
    throw trap("arity-mismatch", `${c.tag} expects ${c.n} field(s), got ${args.length}`, site);
  if (c === $ERR && !$isErr(args[0]))
    throw trap("err-operand", "Err expects a declared error", site);
  return variant(c, args);
}

// How a run goes on once a release or a discard has finished: a kind, and `a`, `b` and `c`.
const NX_VALUE = 0; // value
const NX_GIVE = 1; // value, capture, ctx
const NX_RUN = 2; // -, span, ctx
const NX_TRANSFER = 3; // kind, value, id, anchor
const NX_FAIL = 4; // error, anchor

function proceed(n) {
  switch (n.kind) {
    case NX_VALUE:
      return give(n.a);
    case NX_GIVE:
      M.ctx = n.c;
      return giveChecked(n.a, n.b);
    case NX_RUN:
      M.ctx = n.c;
      if (M.trace !== null) M.trace.span = n.b;
      M.mode = RUN;
      return;
    case NX_TRANSFER:
      transfer(n.a, n.b, n.c);
      M.t_to = n.d;
      return;
    default:
      failWith(n.a);
      M.t_to = n.b;
  }
}
/** The control transfer under way, to go on with later. */
const going = () => ({ kind: NX_TRANSFER, a: M.t_kind, b: M.t_val, c: M.t_id, d: M.t_to });

function builtin(d, f, args, site, capture) {
  if (f.what === "task" || f.what === "task scope")
    throw trap("not-callable", `${f.name} is not callable`, site);
  if (args.length !== f.n)
    throw trap("arity-mismatch", `${f.name} expects ${f.n} argument(s), got ${args.length}`, site);
  const [a, b] = args;
  switch (f.what) {
    //#if $b.each | $b.map
    case "each":
    case "map":
      if (!(a instanceof $List))
        throw trap("type-mismatch", `${f.name} expects a List, got ${show(a)}`, site);
      return eachOf(d, b, a.a, f.what === "map" ? [] : null);
    //#end
    //#if $fixedFn
    case "fixed":
      return $fixed(f.type, f.name, a, b, site);
    //#end
    //#if $b.filled
    case "filled":
      return $filled(a, b, site);
    //#end
    //#if $b.get
    case "get":
      return $get(a, b, site);
    //#end
    //#if $b.length
    case "length":
      return $length(a, site);
    //#end
    //#if $b.by
    case "by":
      if (!(a instanceof $Range) || !$isInt(b))
        throw trap(
          "type-mismatch",
          `Range.by expects a Range and an Int step, got ${show(a)} and ${show(b)}`,
          site,
        );
      if (b < 1)
        throw trap(
          "invalid-step",
          `Range.by needs a step of at least 1, got ${b}${b === 0 ? "" : "; to count down, use reversed(Range.by(range, n))"}`,
          site,
        );
      return new $Stepped(a._0, a._1, b);
    //#end
    //#if $b.scalars
    case "scalars":
      if (typeof a !== "string")
        throw trap("type-mismatch", `String.scalars expects a String, got ${show(a)}`, site);
      return new $Scalars(a);
    //#end
    //#if $b.str_length
    case "str_length":
      return $strLength($strText(f, a, site), a.length);
    //#end
    //#if $b.str_find
    case "str_find": {
      const at = $strText(f, a, site).indexOf($strText(f, b, site));
      return at < 0 ? $NONE : $Some($strLength(a, at));
    }
    //#end
    //#if $b.str_slice
    case "str_slice":
      return $strSlice($strText(f, a, site), b, args[2], site);
    //#end
    //#if $b.str_split
    case "str_split":
      return $strSplit($strText(f, a, site), $strText(f, b, site), site);
    //#end
    //#if $b.str_join
    case "str_join":
      return $strJoin(a, b, site);
    //#end
    //#if $b.float_from
    case "float_from":
      return $floatFrom(a, site);
    //#end
    //#if $b.float_floor
    case "float_floor":
      return $floatFloor(a, site);
    //#end
    //#if $b.float_sqrt
    case "float_sqrt":
      return $floatSqrt(a, site);
    //#end
    //#if $b.iterate_start
    case "iterate_start":
      return traversalStart(a, site);
    //#end
    //#if $b.iterate_step
    case "iterate_step":
      return traversalStep(a, b, site);
    //#end
    //#if $b.reverse_start
    case "reverse_start":
      return reverseStart(a, site);
    //#end
    //#if $b.reverse_step
    case "reverse_step":
      return reverseStep(a, b, site);
    //#end
    //#if $b.boundary
    case "boundary":
      return wait(() => {
        const id = ++M.boundaries;
        push({ kind: BOUNDARY, id });
        call(a, [new Builtin("exit", "exit", 1, id)], site, false);
      });
    //#end
    //#if $b.effect_perform | $b.perform
    case "perform":
      return wait(() => perform(a, site, capture, f.id));
    //#end
    //#if $b.bracket | $b.data_bracket
    case "bracket":
      return wait(() => {
        push({ kind: ACQUIRE, release: b, body: args[2], data: f.data });
        call(a, [], site, true);
      });
    //#end
    //#if Builtin exit
    case "exit":
      return wait(() => transfer(TR_EXIT, a, f.id));
    //#end
    //#if $b.caused_by
    case "caused_by":
      return $ret(a);
    //#end
    //#if $b.seconds
    case "seconds":
      if (!$isInt(a)) throw trap("type-mismatch", `seconds expects an Int, got ${show(a)}`, site);
      return a;
    //#end
    //#if $b.scope | $b.data_scope
    case "scope":
      return wait(() => taskScope(a, f.data, site));
    //#end
    //#if $b.fork | $b.data_fork | Builtin fork
    case "fork":
      return wait(() => taskFork(f.id, a, f.data, site));
    //#end
    //#if $b.delegate | Builtin delegate
    case "delegate":
      return taskDelegate(f.id, a, b, site);
    //#end
    //#if Builtin resolve
    case "resolve":
      return wait(() => resolveDelegated(f.id, a, site));
    //#end
    //#if $b.actor
    case "actor":
      return wait(() => startActor(a, b, site));
    //#end
  }
  throw internal("an unknown builtin");
}

/** `a` as the text that the function `f` of `String` expects. */
function $strText(f, a, site) {
  if (typeof a !== "string")
    throw trap("type-mismatch", `${f.name} expects a String, got ${show(a)}`, site);
  return a;
}
/** How many scalar values start before UTF-16 unit `end` of `s`. */
function $strLength(s, end) {
  let n = end;
  for (let i = 1; i < end; i++) {
    const u = s.charCodeAt(i);
    if (u >= 0xdc00 && u <= 0xdfff && s.charCodeAt(i - 1) >>> 10 === 0x36) n--;
  }
  return n;
}
/** The scalar values of `s` from position `from` up to `to`. */
function $strSlice(s, from, to, site) {
  if (!$isInt(from) || !$isInt(to))
    throw trap(
      "type-mismatch",
      `String.slice expects two Int positions, got ${show(from)} and ${show(to)}`,
      site,
    );
  const n = s.length;
  const after = (i, count) => {
    for (; count > 0 && i < n; count--)
      i += s.charCodeAt(i) >>> 10 === 0x36 && s.charCodeAt(i + 1) >>> 10 === 0x37 ? 2 : 1;
    return i;
  };
  const first = from < 0 ? 0 : Number(from);
  const last = to < 0 ? 0 : Number(to);
  if (last <= first) return "";
  const start = after(0, first);
  return s.slice(start, after(start, last - first));
}

function $strSplit(s, separator, site) {
  const pieces = separator === "" ? [s] : s.split(separator);
  if (pieces.length > M.max_items)
    throw trap(
      "list-limit",
      `String.split gives ${pieces.length} pieces, more than the run's limit of ${M.max_items} list items`,
      site,
    );
  return new $List(pieces, 0);
}
function $strJoin(parts, separator, site) {
  if (!(parts instanceof $List) || typeof separator !== "string")
    throw trap(
      "type-mismatch",
      `String.join expects a List and a String, got ${show(parts)} and ${show(separator)}`,
      site,
    );
  for (const part of parts.a)
    if (typeof part !== "string")
      throw trap(
        "type-mismatch",
        `String.join expects a List of String, got ${show(part)} in it`,
        site,
      );
  return parts.a.join(separator);
}

function $floatFrom(a, site) {
  if (!$isInt(a)) throw trap("type-mismatch", `Float.from expects an Int, got ${show(a)}`, site);
  const x = Number(a);
  if (!Number.isFinite(x))
    throw trap("float-overflow", "Float.from overflowed the Float range", site);
  return new $Float(x);
}
function $floatFloor(a, site) {
  if (!(a instanceof $Float))
    throw trap("type-mismatch", `Float.floor expects a Float, got ${show(a)}`, site);
  // An Int has no -0.
  const n = Math.floor(a.v) + 0;
  return Number.isSafeInteger(n) ? n : BigInt(n);
}
function $floatSqrt(a, site) {
  if (!(a instanceof $Float))
    throw trap("type-mismatch", `Float.sqrt expects a Float, got ${show(a)}`, site);
  if (a.v < 0)
    throw trap("negative-root", `Float.sqrt needs a number of at least 0, got ${show(a)}`, site);
  return new $Float(Math.sqrt(a.v));
}

function $length(a, site) {
  if (!(a instanceof $List))
    throw trap("type-mismatch", `List.length expects a List, got ${show(a)}`, site);
  return a.a.length;
}
function $get(a, i, site) {
  if (!(a instanceof $List) || !$isInt(i))
    throw trap(
      "type-mismatch",
      `List.get expects a List and an Int, got ${show(a)} and ${show(i)}`,
      site,
    );
  const p = position(i, a.a.length);
  return p === a.a.length ? $NONE : $Some(a.a[p]);
}
function $filled(count, v, site) {
  if (!$isInt(count))
    throw trap("type-mismatch", `List.filled expects an Int count, got ${show(count)}`, site);
  if (count < 0)
    throw trap("negative-count", `List.filled needs a count of at least 0, got ${count}`, site);
  if (count > M.max_items)
    throw trap(
      "list-limit",
      `List.filled(${count}, ...) exceeds the run's limit of ${M.max_items} list items`,
      site,
    );
  const items = [];
  for (let i = 0; i < count; i++) items.push(v);
  return new $List(items, 0);
}

/** `List.each` and, with `out`, `List.map`. */
function eachOf(d, f, list, out) {
  if (d >= $D) {
    return wait(() => {
      push({ kind: EACH, f, list, next: 0, out });
      each(M.k);
    });
  }
  const own = f instanceof $Fn && f.n === 1;
  for (let i = 0; i < list.length;) {
    const item = list[i++];
    const r = own ? f.u(d + 2, f, item) : $call(d + 1, f, [item], -1, false);
    if (r === $S) {
      if (M.sig === SIG_ACT) return later({ kind: EACH, f, list, next: i, out });
      M.sig = SIG_RAISE;
      return $S;
    }
    if (out !== null) out.push(r);
  }
  return out === null ? $U : new $List(out, 0);
}
/** Call the function of the `EACH` frame on top on its next item, or complete. */
function each(f) {
  if (f.next >= f.list.length) {
    pop();
    return give(f.out === null ? $U : new $List(f.out, 0));
  }
  call(f.f, [f.list[f.next++]], -1, false);
}

/** Leave the `BRACKET` frame on top: run the release first. */
function leaveBracket(next) {
  const f = pop();
  push({ kind: RELEASE, wrap: f.wrap, next });
  call(f.release, [f.resource], -1, true);
}

/** Continue the frame `f` on top of the stack with `M.val`. */
function resumeBuiltin(f) {
  const v = M.val;
  switch (f.kind) {
    //#if kind EACH
    case EACH:
      if (f.out !== null) f.out.push(v);
      return each(f);
    //#end
    //#if kind BOUNDARY
    case BOUNDARY:
      pop();
      return;
    //#end
    //#if kind ACQUIRE
    case ACQUIRE: {
      pop();
      // A failed acquire runs neither use nor release.
      if (isVariantOf(v, $ERR)) {
        endMask();
        return;
      }
      const wrap = isVariantOf(v, $OK);
      const resource = wrap ? v._0 : v;
      push({ kind: BRACKET, release: f.release, resource, wrap, data: f.data });
      // A cancellation that waited skips the use, and releases what was acquired.
      if (endMask()) return;
      return call(f.body, [resource], -1, true);
    }
    //#end
    //#if kind BRACKET
    case BRACKET:
      return leaveBracket({ kind: NX_VALUE, a: f.data ? $Ok(v) : v });
    //#end
    //#if kind RELEASE
    case RELEASE:
      return released(f, v);
    //#end
    //#if kind UNWOUND
    case UNWOUND:
      pop();
      return proceed(f.next);
    //#end
    //#if kind ACTOR_CALL
    case ACTOR_CALL:
      pop();
      return giveChecked(v, f.capture);
    //#end
    //#if kind WAIT_MAP
    case WAIT_MAP:
      pop();
      return call(f.f, [v], -1, true);
    //#end
    //#if kind TASK_START
    case TASK_START:
      pop();
      return call(f.f, [], -1, true);
    //#end
    //#if kind TASK_BASE
    case TASK_BASE:
      pop();
      return f.data ? endTask(EX_SUCCESS, v) : exitTask(v);
    //#end
    //#if kind TASK_SCOPE
    case TASK_SCOPE:
      pop();
      return closeTasks(f.scope, f.closing ? f.next : { kind: NX_VALUE, a: f.data ? $Ok(v) : v });
    //#end
    //#if kind ACTOR
    case ACTOR:
      return leaveActor({ kind: NX_VALUE, a: v });
    //#end
    //#if kind ACTOR_START
    case ACTOR_START:
      pop();
      push({ kind: SETUP, site: -1, body: null, service: f.service, def: configDef(f.config) });
      return runSetup(f.config);
    //#end
    //#if kind ACTOR_REPLY
    case ACTOR_REPLY:
      pop();
      if (f.to !== null && settleWait(f.to, { kind: W_VALUE, branch: 0, value: v })) flush();
      return serve(f.service);
    //#end
  }
  throw internal(`a frame of kind ${f.kind} received a value`);
}

/** The release of the `RELEASE` frame `f` on top completed with `v`. */
function released(f, v) {
  pop();
  const n = f.next;
  const failed = isVariantOf(v, $ERR);
  if (n.kind === NX_VALUE) {
    // The use's failure stays primary; the release's is secondary.
    if (failed && isVariantOf(n.a, $ERR)) M.causes.push(v._0);
    else if (failed) n.a = v;
    else if ((f.wrap || isResult(v)) && !isResult(n.a)) n.a = $Ok(n.a);
  } else if (failed) M.causes.push(v._0);
  // The run may be unwinding for a defect, which stays its outcome.
  if (!(n.kind === NX_TRANSFER && n.a === TR_DEFECT) && endMask()) return;
  proceed(n);
}

// --- effects and handlers (handlers.blood) ----------------------------------------------------------

/** An effect: `ops` are `{ name, n, fallible, unit, wrap, answer }`, and `includes` the names of other effects. */
class Effect {
  constructor(name, ops, includes, hostOnly, wait) {
    this.name = name;
    this.ops = ops;
    this.includes = includes;
    this.hostOnly = hostOnly;
    this.wait = wait;
  }
}
const $effect = (name, ops, includes, hostOnly) => new Effect(name, ops, includes, hostOnly, false);
/** The prelude's `Wait`. */
const $waitEffect = (name, ops, includes, hostOnly) =>
  new Effect(name, ops, includes, hostOnly, true);
const opNamed = (effect, name) => effect.ops.findIndex((o) => o.name === name);

/** An `impl` or a `machine`: `clauses` holds the code for each operation. */
class Def {
  constructor(d) {
    this.name = d.name;
    this.effect = d.effect;
    this.params = d.params;
    this.setup = d.setup;
    this.clauses = d.clauses;
    this.done = d.done ?? null;
    this.machine = d.machine ?? false;
    /** A machine's states, as the family of their constructors, unless its state is a type. */
    this.states = d.states ?? null;
    this.canonical = d.canonical ?? false;
    /** The operations whose clauses all leave their continuation alone. */
    this.direct = d.direct;
    /** Whether a clause names its continuation. */
    this.explicit = d.explicit ?? false;
  }
}
const $def = (d) => new Def(d);
/** An implementation with its arguments. */
class Config {
  constructor(def, args) {
    this.def = def;
    this.args = args;
  }
}
class Installation {
  constructor(def, env, outer, state) {
    this.def = def;
    this.env = env;
    /** The context outside it, where its clauses run. */
    this.outer = outer;
    this.active = true;
    this.state = state;
    /** Of an actor's forwarding capability: the mailbox of its calls. */
    this.calls = null;
  }
}
/** Recursive evidence: an installation that is made later. */
class Cell {
  constructor() {
    this.inst = null;
  }
}
/** An operation as a value: performed by `target`, or a constructor of descriptions (`build`). */
class OpRef {
  constructor(effect, op, target, build) {
    this.effect = effect;
    this.op = op;
    this.target = target;
    this.build = build;
  }
}
/** `Effect<F>.Op(args)`, a description. */
class Request {
  constructor(effect, op, args) {
    this.effect = effect;
    this.op = op;
    this.args = args;
  }
}
/** What a clause's `resume` is. */
class Resume {
  constructor(state, k, span) {
    this.state = state;
    this.k = k;
    this.span = span;
  }
}
const LIVE = 0;
const RESUMED = 1;
const DISCARDED = 2;

const $op = (effect, op) => new OpRef(effect, op, null, false);
const $build = (effect, op) => new OpRef(effect, op, null, true);

const link = (inst, only, parent) => ({ inst, only, parent, rec: null, cell: null });
const isHandler = (v) =>
  v instanceof Effect ||
  v instanceof Def ||
  v instanceof OpRef ||
  v instanceof Installation ||
  v instanceof Config ||
  v instanceof Request ||
  v instanceof Resume ||
  v instanceof Cell;

const provides = (effect, name) => effect.name === name || effect.includes.includes(name);

/** The innermost link of the context that answers `name`, or null. */
function resolveLink(name) {
  for (let l = M.ctx; l !== null; l = l.parent) {
    if (l.only !== null) {
      if (l.only === name) return l;
    } else if (l.inst !== null && provides(l.inst.def.effect, name)) return l;
  }
  return null;
}
/** The installation a link stands for, or null. A recursive one is gone once its owner ended. */
function linkInstallation(l) {
  if (l === null) return null;
  if (l.rec === null) return l.inst;
  const i = l.cell.inst;
  return i === null || !i.active ? null : i;
}
/** Evidence of `name` as a value, or `other`. */
function $evidence(name, other) {
  const l = resolveLink(name);
  if (l === null) return other;
  return l.inst ?? l.cell ?? other;
}
function resolveDeferred(v) {
  if (!(v instanceof Cell)) return v;
  if (v.inst === null || !v.inst.active)
    throw trap("inactive-installation", "Recursive evidence is no longer active", -1);
  return v.inst;
}

/**
 * `body given v`: install `v0` and run `body`, a unit over the values `env`. `alias`: the name the body has
 * for the installation, or null. `only`: the one effect it answers, or null.
 */
function $given(d, v0, body, env, alias, only, site) {
  if (d >= $D || M.trace !== null) return wait(() => install(v0, body, env, alias, only, site));
  // On the JavaScript stack, as long as nothing waits.
  const def = configDef(v0);
  if (def === null) return rebind(d, v0, body, env, alias, only, site);
  const { ctx, prompt, frames } = M;
  let opened = { kind: SETUP, site, body, env, alias, def };
  try {
    const ready =
      v0 instanceof Config ? def.setup(d + 3, null, ...v0.args) : def.setup(d + 3, null);
    if (ready === $S) return later(opened);
    opened = null;
    checkStates(def, ready, site);
    const inst = new Installation(def, ready.env, ctx, ready.state);
    const p = { kind: PROMPT, inst, ctx, capture: true, below: prompt, depth: 0, span: 0 };
    opened = new Installed(inst, link(inst, null, ctx), p);
    M.ctx = opened.ctx;
    M.prompt = p;
    fillSlots(inst, alias);
    let r = body(d + 3, env, inst);
    M.ctx = ctx;
    M.prompt = prompt;
    if (r === $S) return later(opened);
    inst.active = false;
    if (def.done === null) return r;
    opened = { kind: COMPLETION, capture: true };
    r = def.done(d + 3, ready.env, r);
    return r === $S ? later(opened) : r;
  } catch (e) {
    M.ctx = ctx;
    M.prompt = prompt;
    if (opened !== null) frames.push(opened);
    throw e;
  }
}
/**
 * `given`s directly inside one another, with nothing else in their bodies. `v0` is what the outermost installs. Each of
 * `layers` is what one installs (a number: what the body of that one got), its alias and its `only`. `body` is the
 * innermost one's, over `env`, where the anchor of the unit around them all is at `anchor`.
 */
const $givens = (d, v0, layers, body, env, anchor, site) =>
  $given(
    d,
    v0,
    layer,
    { layers, i: 1, got: [], body, env, anchor, site },
    layers[0][1],
    layers[0][2],
    site,
  );
function layer(d, s, inst) {
  const { layers, i, body, env, anchor, site } = s;
  const [v, alias, only] = layers[i];
  const got = [...s.got, inst];
  const last = i + 1 === layers.length;
  const r = $given(
    d + 1,
    typeof v === "number" ? got[v] : v,
    last ? body : layer,
    last ? env : { layers, i: i + 1, got, body, env, anchor, site },
    alias,
    only,
    site,
  );
  return r === $S ? $keep(BODY, layered, 0, [], null, env[anchor]) : r;
}
/** What was inside is what `layer` gives. */
const layered = (f, v) => v;
const $once = (make) => {
  let made = null;
  return () => (made ??= make());
};

/** The same where `v0` needs no installation. */
function rebind(d, v0, body, env, alias, only, site) {
  const v = resolveDeferred(v0);
  const l = rebound(v, alias, only, site);
  if (l === null) return wait(() => install(v, body, env, alias, only, site));
  const { ctx, frames } = M;
  M.ctx = l;
  try {
    const r = body(d + 3, env, v);
    M.ctx = ctx;
    return r === $S ? later(new Rebound(l, ctx)) : r;
  } catch (e) {
    M.ctx = ctx;
    frames.push(new Rebound(l, ctx));
    throw e;
  }
}
/** Something that ran on the JavaScript stack and has to go on from the heap. */
class Opened {}
/** An installation. */
class Installed extends Opened {
  constructor(inst, ctx, prompt) {
    super();
    this.inst = inst;
    this.ctx = ctx;
    this.prompt = prompt;
  }
  place() {
    M.ctx = this.ctx;
    push({ kind: OWNER, inst: this.inst });
    this.prompt.depth = M.depth;
    push(this.prompt);
    M.prompt = this.prompt;
  }
}
class Rebound extends Opened {
  constructor(ctx, outer) {
    super();
    this.ctx = ctx;
    this.outer = outer;
  }
  place() {
    push({ kind: REBIND, ctx: this.outer });
    M.ctx = this.ctx;
  }
}
/** A clause that answers a request. */
class Answering extends Opened {
  constructor(inst, prompt, op, args, site, capture) {
    super();
    this.inst = inst;
    this.prompt = prompt;
    this.op = op;
    this.args = args;
    this.site = site;
    this.capture = capture;
  }
  place() {
    openClause(this.inst, this.prompt, this.op, this.args, this.site, this.capture);
  }
}
/** What `opened` called gave `$S`: it goes on from the heap, with whatever that means. */
function later(opened) {
  const { frames, sig, val, mode, t_kind, t_val, t_id, t_to } = M;
  if (sig === SIG_ACT) {
    // An `error` value fails there.
    if (frames.length > 0) frames[frames.length - 1].capture = false;
    frames.push(opened);
    return $S;
  }
  frames.push(opened);
  return wait(() => {
    M.sig = sig;
    M.val = val;
    M.mode = mode;
    M.t_kind = t_kind;
    M.t_val = t_val;
    M.t_id = t_id;
    M.t_to = t_to;
    settle($S, false, false);
  });
}

function install(v0, body, env, alias, only, site) {
  const v = resolveDeferred(v0);
  const l = rebound(v, alias, only, site);
  if (l !== null) {
    push({ kind: REBIND, ctx: M.ctx });
    M.ctx = l;
    return enterBody(body, env, v);
  }
  const def = configDef(v);
  if (def === null)
    throw trap(
      "type-mismatch",
      "given expects a configured implementation or live reference",
      site,
    );
  push({ kind: SETUP, site, body, env, alias, def });
  runSetup(v);
}
/** The context where `v`, which needs no installation, answers; null: it has to be installed. */
function rebound(v, alias, only, site) {
  // An explicit rebinding of a host receiver masks inner defaults, also of the interfaces that it includes.
  if (v instanceof Effect && v.hostOnly) {
    let l = M.ctx;
    for (const name of only !== null ? [only] : [v.name, ...v.includes]) {
      l = link(null, name, l);
      l.cell = v;
    }
    return l;
  }
  if (v instanceof Installation) {
    if (!v.active) throw trap("inactive-installation", "Installation is no longer active", site);
    // Rebinding changes the default, not the owner of the continuation.
    fillSlots(v, alias);
    return link(v, only, M.ctx);
  }
  if (v !== $U || only === null) return null;
  // Unit masks a missing host binding. With an alias of the compiler's it reserves a recursive slot for a later
  // canonical binding.
  const l = link(null, only, M.ctx);
  if (alias !== null) {
    l.rec = alias;
    l.cell = new Cell();
  }
  return l;
}
/** The definition that `config` configures, or null. */
const configDef = (config) =>
  config instanceof Config
    ? config.def
    : config instanceof Def && config.params === 0
      ? config
      : null;

/** Run the setup of a configured implementation: once for each installation, outside it. */
function runSetup(config) {
  const def = configDef(config);
  settle(def.setup(0, null, ...(config instanceof Config ? config.args : [])), false, false);
}
/** What a setup ends with: the values its clauses use, and a machine's initial state. */
const $ready = (env, state) => ({ env, state });

/** The setup above the `SETUP` frame `f` has finished with `ready`. */
function installed(f, ready) {
  pop();
  const { def } = f;
  checkStates(def, ready, f.site);
  const outer = M.ctx;
  const inst = new Installation(def, ready.env, outer, ready.state);
  M.ctx = link(inst, null, outer);
  push({ kind: OWNER, inst });
  const p = {
    kind: PROMPT,
    inst,
    ctx: outer,
    capture: true,
    below: M.prompt,
    depth: M.depth,
    span: M.trace === null ? 0 : M.trace.span,
  };
  push(p);
  M.prompt = p;
  //#if kind ACTOR_START
  if (f.service !== undefined) return actorReady(f.service);
  //#end
  fillSlots(inst, f.alias);
  enterBody(f.body, f.env, inst);
}
function checkStates(def, ready, site) {
  if (!def.machine || isState(def, ready.state)) return;
  throw trap(
    "type-mismatch",
    `${theMachine(def.name)}: initial must be one of its states, got ${show(ready.state)}`,
    site,
  );
}
const isState = (def, v) => def.states === null || (v instanceof $V && v.k.family === def.states);

/** A canonical installation bound to `alias` fills the recursive slots reserved for it. */
function fillSlots(inst, alias) {
  if (alias === null || !inst.def.canonical) return;
  for (let l = inst.outer; l !== null; l = l.parent) {
    if (l.rec === alias && l.cell.inst === null) l.cell.inst = inst;
  }
}
const enterBody = (body, env, v) => settle(body(0, env, v), false, false);

/** Select operation `name` of `v`, and perform it if it takes no arguments. `build`: describe it instead. */
function $member(d, v0, name, build, site) {
  //#if Builtin task | Builtin task scope | Builtin resolve
  if (v0 instanceof Builtin && ["task", "task scope", "resolve"].includes(v0.what))
    return taskMember(v0, name, site);
  //#end
  const v = resolveDeferred(v0);
  let effect;
  let target = null;
  if (v instanceof Effect) effect = v;
  else if (v instanceof Installation) {
    if (!v.active) throw trap("inactive-installation", "Installation is no longer active", site);
    effect = v.def.effect;
    target = v;
  } else throw trap("type-mismatch", `Cannot select .${name} from ${show(v)}`, site);
  const op = opNamed(effect, name);
  if (op < 0) throw trap("unknown-operation", `${effect.name} has no operation ${name}`, site);
  if (build && target !== null)
    throw trap("type-mismatch", "A request constructor requires an interface type", site);
  if (effect.ops[op].n === 0 && !build) return ask(d, effect, op, target, [], site, true);
  return new OpRef(effect, op, target, build);
}
/** `tasks.Delegate` of a scope. */
const $delegateMember = $member;
/** A read of `name` that can be a field or an operation. */
const $select = (d, v, name, site) =>
  isHandler(v) ? $member(d, v, name, false, site) : $field(v, name, site);

/** Perform operation `op` of `effect`. */
const $perform = (d, effect, op, args, site, capture) =>
  ask(d, effect, op, null, args, site, capture);
/**
 * The same, of `target` if there is one. A clause that leaves its continuation alone is a function call: it runs on the
 * JavaScript stack, above whoever asks, until something waits.
 */
function ask(d, effect, op, target, args, site, capture) {
  //#if new Installation
  let inst = null;
  let p = M.prompt;
  if (d < $D && M.trace === null) {
    inst = target;
    if (inst === null && !effect.hostOnly) inst = linkInstallation(resolveLink(effect.name));
    if (inst !== null) {
      if (inst.active && inst.calls === null && inst.def.effect === effect && inst.def.direct[op]) {
        while (p !== null && p.inst !== inst) p = p.below;
        if (p === null && !inst.def.canonical) inst = null;
      } else inst = null;
    }
  }
  if (inst !== null) {
    const { ctx, prompt, frames } = M;
    const { def } = inst;
    // A clause runs in the context outside its installation.
    M.ctx = inst.outer;
    if (p !== null) M.prompt = p.below;
    let r;
    try {
      r = def.clauses[op](d + 3, inst, ...args, { inst, op, site });
      if (def.machine && r !== $S) {
        const t = transition(inst, op, r);
        inst.state = t[0];
        r = t[1];
      }
    } catch (e) {
      M.ctx = ctx;
      M.prompt = prompt;
      frames.push(new Answering(inst, p, op, args, site, capture));
      throw e;
    }
    M.ctx = ctx;
    M.prompt = prompt;
    if (r === $S) return later(new Answering(inst, p, op, args, site, capture));
    if (capture || typeof r !== "object" || !$isErr(r)) return r;
    M.sig = SIG_RAISE;
    M.val = r;
    return $S;
  }
  //#end
  return wait(() => dispatch(effect, op, target, args, site, capture, null));
}

function describe(effect, op, args) {
  return `<op ${effect.name}.${effect.ops[op].name}(${args.map(show).join(", ")})>`;
}
const describeDef = (def) => (def.machine ? theMachine(def.name) : theImpl(def.name));

/** Route a request: to its explicit `target`, else the nearest installation of its effect (or private `slot`), else the host. */
function dispatch(effect, op, target, args, site, capture, slot) {
  let inst = target;
  if (inst === null && !effect.hostOnly) {
    const l = resolveLink(slot ?? effect.name);
    inst = linkInstallation(l);
    // The host answers as the interface that it was asked for, which can include this one.
    if (inst === null && l?.cell instanceof Effect) {
      op = opNamed(l.cell, effect.ops[op].name);
      effect = l.cell;
    }
  }
  if (inst === null) {
    if (M.trace !== null) M.trace.asked = traceOp(effect, op, args, null, false);
    M.pending = { effect, op, args, capture };
    M.mode = STOPPED;
    return;
  }
  //#if new Installation
  // A request of an included interface: the same operation, by name.
  const { def } = inst;
  if (def.effect !== effect && def.effect.name !== effect.name) {
    const own = opNamed(def.effect, effect.ops[op].name);
    if (own >= 0) {
      effect = def.effect;
      op = own;
    }
  }
  if (!inst.active) {
    // An actor's forwarding capability reached past its wrapper.
    if (inst.calls !== null)
      throw trap(
        "inactive-installation",
        `The actor serving ${effect.name} has stopped; its capability cannot be used outside the actor's callback`,
        site,
      );
    throw trap("inactive-installation", `Installation of ${def.name} is no longer active`, site);
  }
  //#if kind ACTOR
  if (inst.calls !== null) {
    if (M.trace !== null) M.trace.asked = traceOp(effect, op, args, def, true);
    return callActor(inst.calls, effect, op, args, site, capture);
  }
  //#end
  let p = M.prompt;
  while (p !== null && p.inst !== inst) p = p.below;
  // A forked task's stack holds no prompt of the installations it inherited: their clauses run in place, as those
  // of canonical evidence do. Otherwise the request comes from inside one of the installation's own clauses.
  if (p === null && !def.canonical && (M.sched === null || inOwnClause(inst))) {
    throw trap(
      "self-request",
      `Defect: ${describeDef(def)} received ${describe(effect, op, args)} from inside its own clause`,
      site,
    );
  }
  const f = openClause(inst, p, op, args, site, capture);
  settle(def.clauses[op](0, inst, ...args, f), false, false);
  //#end
}
function inOwnClause(inst) {
  for (let f = M.k; f !== null; f = f.b) if (f.kind === CLAUSE && f.inst === inst) return true;
  return false;
}

/** Suspend the top of the stack for a request to `inst`, whose prompt is `prompt`; null: in place. */
function openClause(inst, prompt, op, args, site, capture) {
  // How an explicit clause's value goes on: as the prompt's would have.
  const ctx = prompt === null ? null : prompt.ctx;
  const outer = prompt === null ? false : prompt.capture;
  const k = captureKont(prompt, capture);
  // A clause runs in the context outside its installation.
  M.ctx = inst.outer;
  const f = {
    kind: CLAUSE,
    inst,
    op,
    explicit: false,
    k,
    ctx,
    capture: outer,
    site,
    span: 0,
    around: 0,
  };
  push(f);
  if (M.trace !== null) traceClause(f, prompt, args);
  return f;
}

/** The matched clause names its continuation: the resumption. */
function $resumption(f) {
  if (f.k.bottom === null) {
    throw trap(
      "unsupported",
      `${describeDef(f.inst.def)} resumes explicitly; a forked task cannot use it, since its continuation would cross tasks (provisional)`,
      f.site,
    );
  }
  f.explicit = true;
  return (f.k = new Resume(LIVE, f.k, f.span));
}
/** The same for a clause that names it `_`: the continuation is discarded before the clause goes on. */
function $discard(f) {
  const { k } = f;
  $resumption(f);
  f.k = new Resume(DISCARDED, null, f.span);
  return wait(() =>
    discard(k, { kind: NX_RUN, a: null, b: M.trace === null ? 0 : M.trace.span, c: M.ctx }),
  );
}

/** No clause for the operation takes its arguments. */
function $noClause(f, args) {
  const { inst, op, site } = f;
  const { def } = inst;
  if (def.machine)
    return trap(
      "no-clause",
      `${theMachine(def.name)} has no transition for ${describe(def.effect, op, args)} in state ${show(inst.state)}`,
      site,
    );
  return trap(
    "no-clause",
    `No clause of ${theImpl(def.name)} matched ${describe(def.effect, op, args)}`,
    site,
  );
}
/** The implementation has no clause for the operation at all. */
const $missing = (d, _, ...args) => {
  const f = args.pop();
  const { def } = f.inst;
  if (def.machine) throw $noClause(f, args);
  throw trap(
    "no-clause",
    `${theImpl(def.name)} has no clause for ${def.effect.name}.${def.effect.ops[f.op].name}`,
    f.site,
  );
};

/** Split what a transition gave into the next state and the operation's answer. */
function transition(inst, op, v) {
  const { def } = inst;
  const o = def.effect.ops[op];
  if (o.unit) {
    if (!isState(def, v))
      throw trap(
        "type-mismatch",
        `${def.name}: the ${o.name} clause must return the next state, got ${show(v)}`,
        -1,
      );
    return [v, $wrap(o.wrap, $U)];
  }
  if (v instanceof $T2 && isState(def, v._0)) return [v._0, v._1];
  throw trap(
    "type-mismatch",
    `${def.name}: the ${o.name} clause must return (next state, reply), got ${show(v)}`,
    -1,
  );
}

const W_OK = 1;
const W_SOME = 2;
const W_OK_SOME = 3;
const W_DISCARD = 4;
/** `v` in the constructors that the checker decided on. */
function $wrap(wrap, v) {
  switch (wrap) {
    case W_OK:
      return $Ok(v);
    case W_SOME:
      return $Some(v);
    case W_OK_SOME:
      return $Ok($Some(v));
    case W_DISCARD:
      return $U;
  }
  return v;
}
/** The `(next state, reply)` of a transition, its reply wrapped. */
function $reply(wrap, v, site) {
  if (!(v instanceof $T2))
    throw trap(
      "type-mismatch",
      `A transition must return (next state, reply), got ${show(v)}`,
      site,
    );
  return new $T2(v._0, $wrap(wrap, v._1));
}
/**
 * `v*` under the row projection `wrap`: the payload in `M.val`, and `$S`, unless `v` returns from the function,
 * which it then is.
 */
function $forward(wrap, v, site) {
  let left = v;
  if (wrap === 0) {
    M.val = v;
    return $S;
  }
  if (wrap === W_OK || wrap === W_OK_SOME) {
    if (isVariantOf(v, $ERR)) return v;
    if (isVariantOf(v, $OK)) {
      left = v._0;
      if (wrap === W_OK || isVariantOf(left, $SOME)) {
        M.val = wrap === W_OK ? left : left._0;
        return $S;
      }
      if (left === $NONE) return v;
    }
  } else if (wrap === W_SOME) {
    if (v === $NONE) return v;
    if (isVariantOf(v, $SOME)) {
      M.val = v._0;
      return $S;
    }
  }
  throw trap("propagate-non-result", `* expects the shape of its row, got ${show(left)}`, site);
}

// A continuation: the frames from a prompt to the top of the stack, with what goes on with them.

/** Take the frames from `prompt` to the top; null: none, for a clause running in place. */
function captureKont(prompt, capture) {
  const k = {
    top: null,
    prompt: null,
    bottom: null,
    depth: 0,
    ctx: M.ctx,
    capture,
    task: M.sched === null ? null : M.sched.current,
    span: M.trace === null ? 0 : M.trace.span,
  };
  if (prompt === null) return k;
  k.top = M.k;
  k.prompt = M.prompt;
  k.bottom = prompt;
  k.depth = M.depth - prompt.depth;
  M.k = prompt.b;
  M.prompt = prompt.below;
  M.depth = prompt.depth;
  M.ctx = null;
  return k;
}
/** Put `k` back on top of the stack; whether it takes an `error` value. It is spent. */
function reinstate(k) {
  const { bottom } = k;
  if (bottom !== null) {
    // Prompts record the depth below them, which moves with the frames.
    const moved = M.depth - bottom.depth;
    for (let p = k.prompt; p !== bottom; p = p.below) p.depth += moved;
    bottom.depth = M.depth;
    bottom.below = M.prompt;
    bottom.b = M.k;
    M.k = k.top;
    M.prompt = k.prompt;
    M.depth += k.depth;
    k.top = null;
    k.prompt = null;
    k.bottom = null;
  }
  M.ctx = k.ctx;
  if (M.trace !== null) M.trace.span = k.span;
  return k.capture;
}
/** The continuation that the clause of frame `f` still holds, or null. */
const stillHeld = (f) => (!f.explicit ? f.k : f.k.state === LIVE ? f.k.k : null);

/** The current task goes on with `k0`, which another one took: what is open in it is this task's to close from now on. */
function takeOver(k0) {
  const to = M.sched.current;
  k0.task = to;
  for (const f of framesOf(k0)) {
    if (f.kind === CLAUSE && stillHeld(f) !== null) stillHeld(f).task = to;
    if (f.kind !== TASK_SCOPE && f.kind !== ACTOR) continue;
    disownScope(f.scope);
    f.scope.owner = to;
    to.scopes.push(f.scope);
  }
}
/** Task `from` no longer holds a continuation. A cancellation that waited for an acquire or a release in it starts now. */
function endHold(from) {
  if (!from.fiber.cancel_requested || masks(from.fiber.k)) return;
  from.fiber.cancel_requested = false;
  from.cancel = CN_NONE;
  requestCancel(from);
  flush();
}
/** The frames of `k0`, and of the continuations that clauses in it hold. */
function* framesOf(k0) {
  const work = [k0];
  while (work.length > 0) {
    const k = work.pop();
    for (let f = k.top; f !== null; f = f.b) {
      yield f;
      if (f.kind === CLAUSE && stillHeld(f) !== null) work.push(stillHeld(f));
      if (f === k.bottom) break;
    }
  }
}
/**
 * Whether discarding `k` must run code, as it must to end tasks and actors. So it must when a cancellation waits for an
 * acquire in it.
 */
function needsCleanup(k) {
  for (const f of framesOf(k))
    if (
      f.kind === BRACKET ||
      f.kind === RELEASE ||
      f.kind === TASK_SCOPE ||
      f.kind === ACTOR ||
      (f.kind === ACQUIRE && M.cancel_requested)
    )
      return true;
  return false;
}
/** End the installations in `k`. */
function dropKont(k) {
  for (const f of framesOf(k)) if (f.kind === OWNER) f.inst.active = false;
}
/** Whether the stack below frame `top`, or a continuation a clause on it holds, has a frame `wanted`. */
const within = (top, wanted) => findFrame(top, wanted) !== null;
/** The first such frame, or null. */
function findFrame(top, wanted) {
  for (let f = top; f !== null; f = f.b) {
    if (f.kind === wanted) return f;
    if (f.kind === CLAUSE && stillHeld(f) !== null) {
      for (const g of framesOf(stillHeld(f))) if (g.kind === wanted) return g;
    }
  }
  return null;
}
/**
 * Whether a cancellation of the task whose stack ends in frame `top` has to wait: a `bracket` in it has begun to
 * acquire and not finished, or releases.
 */
const masks = (top) => within(top, RELEASE) || within(top, ACQUIRE);

/**
 * An acquire or a release has just ended. If a cancellation waited for it, and for no other one, it starts now: true.
 */
function endMask() {
  if (!M.cancel_requested || masks(M.k)) return false;
  M.cancel_requested = false;
  transfer(TR_CANCEL, $U, 0);
  return true;
}

/** Discard `k` running its cleanup, then go on with `next`. */
function discard(k, next) {
  push({ kind: UNWOUND, next });
  reinstate(k);
  transfer(TR_DISCARD, $U, 0);
}
/** Nobody goes on with the continuation `k`, if there is one. `true`: its cleanup runs first, and then `next`. */
function letGo(k, next) {
  if (k === null) return false;
  if (needsCleanup(k)) {
    discard(k, next);
    return true;
  }
  if (M.trace !== null) traceDropped(k);
  dropKont(k);
  return false;
}
/** The clause that holds resumption `r` finished: its continuation, if it was not resumed. */
function takeKont(r) {
  if (r.state !== LIVE) return null;
  const { k } = r;
  r.state = DISCARDED;
  r.k = null;
  return k;
}

/** Drop the top frame without continuing it: an installation it owns ends. */
function dropTop() {
  const f = M.k;
  if (f.kind === OWNER) f.inst.active = false;
  else if (f.kind === PROMPT) M.prompt = f.below;
  else if (f.kind === CLAUSE && stillHeld(f) !== null) dropKont(stillHeld(f));
  pop();
}

/** Give `M.val` to the handler frame `f` on top. */
function resumeHandler(f) {
  const v = M.val;
  switch (f.kind) {
    //#if kind SETUP
    case SETUP:
      return installed(f, v);
    //#end
    //#if kind REBIND
    case REBIND:
      M.ctx = f.ctx;
      pop();
      return;
    //#end
    //#if kind OWNER
    case OWNER:
      return dropTop();
    //#end
    //#if kind PROMPT
    case PROMPT: {
      M.ctx = f.ctx;
      dropTop();
      const { def, env } = f.inst;
      if (def.done === null) return giveChecked(v, f.capture);
      // The completion clause runs outside the installation.
      push({ kind: COMPLETION, capture: f.capture });
      return settle(def.done(0, env, v), false, false);
    }
    //#end
    //#if kind COMPLETION
    case COMPLETION:
      pop();
      return giveChecked(v, f.capture);
    //#end
    //#if kind CLAUSE
    case CLAUSE: {
      const span = M.trace === null ? 0 : clauseSpan(f);
      pop();
      if (!f.explicit) {
        let answer = v;
        if (f.inst.def.machine) {
          const t = transition(f.inst, f.op, v);
          // Commit before the answer is given.
          f.inst.state = t[0];
          answer = t[1];
        }
        const c = reinstate(f.k);
        if (M.trace !== null) traceAnswer(span, answer);
        return giveChecked(answer, c);
      }
      const left = takeKont(f.k);
      if (M.trace !== null) {
        traceEnd(span, "abandoned");
        M.trace.span = f.around;
      }
      //#if new Resume
      if (letGo(left, { kind: NX_GIVE, a: v, b: f.capture, c: f.ctx })) return;
      //#end
      M.ctx = f.ctx;
      return giveChecked(v, f.capture);
    }
    //#end
  }
}

/** The prompt `f` on top is left early: go on outside its installation. */
function leavePrompt(f) {
  M.ctx = f.ctx;
  if (M.trace !== null) M.trace.span = f.span;
}

/** The handler frame `f` on top is left by the control transfer. `true`: a continuation it held is discarded first. */
function abandonHandler(f) {
  if (f.kind === REBIND) M.ctx = f.ctx;
  else if (f.kind === PROMPT) leavePrompt(f);
  else if (f.kind === CLAUSE) {
    if (M.trace !== null) traceAbandon(f);
    const k = f.explicit ? takeKont(f.k) : f.k;
    // The frames below ran in the context of the prompt now inside `k`. A clause that runs in place holds no
    // frames, and those below are the ones that made the request.
    const ctx = f.explicit ? f.ctx : k.bottom !== null ? k.bottom.ctx : k.ctx;
    pop();
    if (letGo(k, going())) return true;
    M.ctx = ctx;
    return false;
  }
  dropTop();
  return false;
}

/** The expected error `M.val` unwinds through the handler frame `f` on top. `true`: it goes on another way. */
function unwindHandler(f) {
  const error = M.val;
  const to = M.t_to;
  if (f.kind === REBIND) M.ctx = f.ctx;
  else if (f.kind === PROMPT) leavePrompt(f);
  else if (f.kind === CLAUSE) {
    // An error on its way out of what the clause resumed isn't the clause's.
    if (M.trace !== null) {
      if (to === null) traceRaise(f, error);
      else tracePassed(f);
    }
    pop();
    if (f.explicit || to !== null) {
      // Not the clause failed: its request is abandoned too.
      const left = f.explicit ? takeKont(f.k) : f.k;
      if (letGo(left, { kind: NX_FAIL, a: error, b: to })) return true;
      if (f.explicit) M.ctx = f.ctx;
      return false;
    }
    // A failed transition leaves the state as it was.
    const { def } = f.inst;
    const o = def.effect.ops[f.op];
    if (!o.fallible) {
      if (M.trace !== null) traceDropped(f.k);
      dropKont(f.k);
      const prefix = def.machine ? `${def.name}: the` : "The";
      throw trap(
        "undeclared-error",
        `${prefix} ${o.name} clause failed with ${show(error)}, but ${o.name} declares no error`,
        f.site,
      );
    }
    giveChecked($Err(error), reinstate(f.k));
    return true;
  }
  dropTop();
  return false;
}

/** `resume(v)`: hand the continuation of `r` its answer, once. */
function resumeKont(r, args, site, capture) {
  if (args.length !== 1)
    throw trap("arity-mismatch", `resume expects 1 argument(s), got ${args.length}`, site);
  if (r.state === RESUMED)
    throw trap(
      "continuation-used",
      "Continuation already resumed; a continuation is one-shot",
      site,
    );
  if (r.state === DISCARDED)
    throw trap("continuation-used", "Continuation was discarded when its clause finished", site);
  const { k } = r;
  const [v] = args;
  if (M.trace !== null) traceAnswer(r.span, v);
  r.state = RESUMED;
  r.k = null;
  // The resumed body's value returns here, to the `resume(v)` call; or, when that call ends its own clause, past the
  // clause, so that a handler which resumes in tail position runs in constant stack.
  let { ctx } = M;
  let after = capture;
  const f = M.k;
  if (f !== null && f.kind === CLAUSE && f.explicit && f.k === r) {
    if (f.inst.def.done === null || f.ctx === M.ctx) {
      ctx = f.ctx;
      after = capture && f.capture;
      pop();
    }
  }
  if (k.bottom !== null) {
    k.bottom.ctx = ctx;
    k.bottom.capture = after;
  }
  //#if new Sched
  if (M.sched !== null) {
    // The code that ran before the first `Task.scope` is the root task's.
    const from = k.task ?? M.sched.root;
    if (from !== M.sched.current) {
      takeOver(k);
      const wrapped = reinstate(k);
      endHold(from);
      return giveChecked(v, wrapped);
    }
  }
  //#end
  giveChecked(v, reinstate(k));
}

/** `Effect.perform(request)`: perform the described operation under the evidence current here. */
function perform(request, site, capture, slot) {
  if (!(request instanceof Request))
    throw trap(
      "type-mismatch",
      `Effect.perform expects a request description, got ${show(request)}`,
      site,
    );
  const { effect, op, args } = request;
  //#if $waitEffect
  if (effect.wait && op >= WAIT_CHOOSE) return invokeWait(request, site);
  //#end
  dispatch(effect, op, null, args, site, capture, slot);
}

// --- the scheduler (scheduler.blood) ----------------------------------------------------------------
//
// Which task runs next follows from logical state and the order of the host's input alone. The ready
// queue is first in, first out; tasks woken by one event join it in creation order. A wait is one
// decision, an object of its own, which goes stale once it settles, is cancelled or its task waits again.

const TS_READY = 0;
const TS_RUNNING = 1;
const TS_PARKED = 2;
const TS_DONE = 3; // exited: its exit can be observed until its scope closes
const TS_GONE = 4;
const TS_DELEGATED = 5; // has no body: its resolver ends it, or its scope does

const CN_NONE = 0;
const CN_REQUESTED = 1;
const CN_DELIVERED = 2;

// How a task ended.
const EX_NONE = 0;
const EX_SUCCESS = 1;
const EX_FAILURE = 2;
const EX_CANCELLED = 3;

// What a parked task goes on with.
const W_VALUE = 1; // branch, value
const W_RECEIVED = 2; // branch, value, and `from`: the decision that waits for the reply, or null
const W_JOINED = 3; // branch, value, exit
const W_SETTLED = 4;
const W_CANCELLED = 5;

class Task {
  constructor(id, path, scope) {
    this.id = id;
    /** The fork indices from the root down: the root is `0`, its second child `0.1`. */
    this.path = path;
    this.scope = scope;
    this.fiber = null;
    this.state = TS_READY;
    this.decision = null;
    this.forks = 0;
    /** The open scopes it owns, in the order they were opened or taken over, actors' included. */
    this.scopes = [];
    this.cancel = CN_NONE;
    this.resume = null;
    this.exit = EX_NONE;
    this.value = $U;
    /** The decisions that observe its exit, with their branches. */
    this.joiners = [];
    this.span = 0;
    /**
     * Of a delegated task: whether its resolver was called, what makes the resolver's answers, and a wait of whoever
     * has the resolver, as last looked up.
     */
    this.resolved = false;
    this.outcome = null;
    this.held = null;
  }
}
class Decision {
  constructor(task) {
    this.task = task;
  }
}
const pending = (d) => d.task.state === TS_PARKED && d.task.decision === d;

class Sched {
  constructor() {
    this.root = null;
    this.tasks = 0;
    this.mailboxes = new Set();
    this.ready = [];
    this.at = 0;
    this.current = null;
    this.woken = [];
    /** What the host did since the last turn: `{ decision, branch, value }`, or a null decision to cancel the run. */
    this.inbox = [];
    /** The outstanding host requests, in issue order: `{ id, decision, branch }`. */
    this.host = [];
    this.requests = 0;
    /** The delegated tasks that nobody resolved yet, in the order they were made. */
    this.delegated = new Set();
    /** What the host has not been told: requests issued, and ids of those withdrawn. */
    this.issued = [];
    this.withdrawn = [];
    /** The number in `M.defects` of the first defect of a task, once the run is failing. */
    this.failing = null;
  }
}
const misuse = (what) => internal(`scheduler: ${what}`);

function spawn(path, scope, fiber) {
  const task = new Task(M.sched.tasks++, path, scope);
  task.fiber = fiber;
  M.sched.ready.push(task);
  return task;
}
const currentTask = () => M.sched.current;

/** Between turns: deliver what the host did, in its order, and take the front of the ready queue; null: nothing can run. */
function nextTurn() {
  const s = M.sched;
  for (const e of s.inbox) {
    if (e.decision === null) requestCancel(e.task ?? s.root, e.task !== undefined);
    else settleWait(e.decision, { kind: W_VALUE, branch: e.branch, value: e.value });
    flush();
  }
  s.inbox = [];
  if (s.at >= s.ready.length) return null;
  const task = s.ready[s.at];
  s.ready[s.at++] = null;
  if (s.at * 2 > s.ready.length) {
    s.ready.splice(0, s.at);
    s.at = 0;
  }
  task.state = TS_RUNNING;
  s.current = task;
  return task;
}

/** Settle a pending decision; false if it is stale. Its task joins the queue at the next `flush`. */
function settleWait(decision, wake) {
  if (!pending(decision)) return false;
  const { task } = decision;
  task.state = TS_READY;
  task.resume = wake;
  M.sched.woken.push(task);
  return true;
}
function flush() {
  const s = M.sched;
  if (s.woken.length === 0) return;
  for (const task of new Set(s.woken.sort((a, b) => a.id - b.id))) s.ready.push(task);
  s.woken = [];
}

/**
 * Cancel `root` and what it forked. A waiting task stops waiting; a ready or running one sees it when it next runs
 * or waits; one that acquires or releases goes on until that is over. `now`: `root` doesn't.
 */
function requestCancel(root, now = false) {
  const work = [root];
  while (work.length > 0) {
    const task = work.pop();
    const atOnce = now && task === root;
    //#if $b.delegate | Builtin delegate
    if (task.state === TS_DELEGATED) resolveTask(task, EX_CANCELLED, $U);
    //#end
    if (task.state >= TS_DONE || (task.cancel !== CN_NONE && !atOnce)) continue;
    task.cancel = CN_REQUESTED;
    const finishes = masks(stackOf(task));
    if (!atOnce && finishes) {
      task.cancel = CN_DELIVERED;
      if (task === M.sched.current) M.cancel_requested = true;
      else task.fiber.cancel_requested = true;
    } else if (task.state === TS_PARKED) {
      task.cancel = CN_DELIVERED;
      task.decision = null;
      task.state = TS_READY;
      task.resume = { kind: W_CANCELLED };
      M.sched.woken.push(task);
    }
    for (const scope of task.scopes) {
      if (!scope.actor && !(scope.masked && finishes))
        for (let i = scope.children.length - 1; i >= 0; i--) work.push(scope.children[i]);
    }
  }
}
/** The top frame of `task`. */
const stackOf = (task) => (task === M.sched.current ? M.k : task.fiber.k);
function cancelScope(scope) {
  for (const c of scope.children) requestCancel(c);
  flush();
}
/** Deliver a requested cancellation to a running task, once. */
function takeCancellation(task) {
  if (task.cancel !== CN_REQUESTED) return false;
  task.cancel = CN_DELIVERED;
  return true;
}

/**
 * A scope of tasks that the current one owns. `masked`: an acquire or a release opened it, and as long as that runs,
 * cancelling the owner leaves its children alone. `actor`: its child is an actor's owner, which is left alone too.
 */
function openScope(actor) {
  const owner = currentTask();
  const scope = {
    owner,
    children: [],
    live: 0,
    closing: null,
    failures: [],
    open: true,
    masked: masks(M.k),
    actor,
  };
  owner.scopes.push(scope);
  return scope;
}
function forkInto(scope, fiber) {
  const owner = currentTask();
  if (!scope.open || scope.owner !== owner) throw misuse("NotScopeOwner");
  const task = spawn(`${owner.path}.${owner.forks++}`, scope, fiber);
  scope.children.push(task);
  scope.live++;
  return task;
}
/**
 * Close the innermost scope of the current task's stack: what its children failed with. Null: some are still live, and the owner
 * waits for the last to exit.
 */
function closeScope(scope) {
  const owner = currentTask();
  if (!scope.open || scope.owner !== owner) throw misuse("NotScopeOwner");
  if (scope.live > 0) {
    const d = new Decision(owner);
    owner.decision = d;
    owner.state = TS_PARKED;
    M.sched.current = null;
    scope.closing = d;
    return null;
  }
  for (const c of scope.children) {
    M.sched.delegated.delete(c);
    c.state = TS_GONE;
    c.exit = EX_NONE;
    c.value = $U;
    c.resume = null;
  }
  scope.open = false;
  scope.children = [];
  disownScope(scope);
  return scope.failures;
}
function disownScope(scope) {
  // A continuation that the task has resumed can have older ones that are further in.
  const { scopes } = scope.owner;
  scopes.splice(scopes.lastIndexOf(scope), 1);
}

/** End the current task: wake its observers, and in its scope record a failure, which cancels its live siblings. */
function exitCurrent(exit, value) {
  const task = currentTask();
  if (task.scopes.length > 0) throw misuse("ScopeStillOpen");
  if (M.trace !== null) traceExit(task, exit, value);
  task.state = TS_DONE;
  task.fiber = null;
  task.exit = exit;
  task.value = value;
  const { joiners, scope } = task;
  task.joiners = [];
  M.sched.current = null;
  for (const [d, branch] of joiners) settleWait(d, { kind: W_JOINED, branch, value, exit });
  if (scope !== null) {
    let closing = null;
    if (--scope.live === 0) {
      closing = scope.closing;
      scope.closing = null;
    }
    if (exit === EX_FAILURE) {
      scope.failures.push(value);
      for (const c of scope.children) requestCancel(c);
    }
    if (closing !== null) settleWait(closing, { kind: W_SETTLED });
  }
  flush();
}

// --- delegated tasks (delegate.blood) -------------------------------------------------------------------
//
// Whoever waits for a task without a body hears that it is abandoned once no other task can still resolve it. That is
// looked up when every task waits. Garbage collection has no say.

function taskDelegate(target, outcome, abandoned, site) {
  const scope = scopeNamed(target, "Delegate", site);
  const { current, delegated } = M.sched;
  if (!scope.open || scope.owner !== current) throw misuse("NotScopeOwner");
  const task = new Task(M.sched.tasks++, "", scope);
  task.state = TS_DELEGATED;
  task.value = abandoned;
  task.outcome = outcome;
  scope.children.push(task);
  delegated.add(task);
  return new $T2(new Builtin("task", "task", 0, task), new Builtin("resolve", "resolve", 1, task));
}
/** `resolve(v)`: tell `outcome` 0 if the task got `v`, 1 if nobody waits for it any more, 2 if this isn't the first call. */
function resolveDelegated(task, v, site) {
  let code = 2;
  if (!task.resolved) {
    task.resolved = true;
    code = 1;
    if (task.state === TS_DELEGATED) {
      code = 0;
      resolveTask(task, EX_SUCCESS, $Ok(v));
      flush();
    }
  }
  call(task.outcome, [code], site, true);
}
/** End a delegated task and wake its observers. */
function resolveTask(task, exit, value) {
  const { joiners } = task;
  task.state = TS_DONE;
  task.exit = exit;
  task.value = value;
  task.joiners = [];
  M.sched.delegated.delete(task);
  for (const [d, branch] of joiners) settleWait(d, { kind: W_JOINED, branch, value, exit });
}
/** Whether somebody waited for a task that nobody can resolve any more, and goes on now. */
function abandoned() {
  let any = false;
  //#if $b.delegate | Builtin delegate
  any = abandonTasks();
  //#end
  return any;
}
/**
 * No task can run: answer who waits for a task that nobody else can resolve any more. False: there is none.
 */
function abandonTasks() {
  const { delegated, mailboxes, root } = M.sched;
  if (delegated.size === 0) return false;
  const isHeld = (d) => d.held !== null && pending(d.held);
  const waitsFor = (task, d) => d.joiners.some(([j]) => j.task === task && pending(j));
  // Whoever had the resolver still has it, as long as it waits for the same thing.
  const open = [...delegated].filter((d) => !isHeld(d) && d.joiners.some(([j]) => pending(j)));
  if (open.length === 0) return false;
  /** Whoever waits for `by` can reach `values`. `task` can't use a resolver of what it waits for itself. */
  const hold = (values, by, task) => {
    const found = reach(values);
    for (const d of open) if (found.has(d) && !waitsFor(task, d)) d.held = by;
  };
  // A call that waits in front of an actor is the actor's to answer.
  for (const mb of mailboxes)
    for (const s of mb.submissions)
      if (s.from !== null && pending(s.from)) hold([s.value], s.from, null);
  const work = [root];
  while (work.length > 0) {
    if (open.every(isHeld)) return false;
    const task = work.pop();
    const { k, ctx, pending: asked } = task.fiber;
    const values = [k, ctx, asked];
    for (const scope of task.scopes) {
      for (const e of scope.failures) values.push(e);
      for (const c of scope.children) if (c.state === TS_PARKED) work.push(c);
    }
    // What it waits for itself is not worth a look.
    if (open.every((d) => isHeld(d) || waitsFor(task, d))) continue;
    hold(values, task.decision, task);
  }
  // Whoever hears it goes on, and no longer waits as `held` says that it has another.
  const gone = open.filter((d) => !isHeld(d));
  for (const d of gone) resolveTask(d, EX_SUCCESS, d.value);
  flush();
  return gone.length > 0;
}
/** What a frame, a value or a continuation has that no code gets a resolver from. */
const UNREAD = new Set(["scope", "service", "calls", "anchor"]);
/** The delegated tasks whose resolvers can be reached from `work`. */
function reach(work) {
  const found = new Set();
  const seen = new Set();
  while (work.length > 0) {
    const v = work.pop();
    if (v === null || typeof v !== "object" || seen.has(v)) continue;
    seen.add(v);
    if (v instanceof Builtin) {
      if (v.what === "resolve") found.add(v.id);
      // Its value is still there to join.
      else if (v.what === "task" && v.id.state === TS_DONE) work.push(v.id.value);
    } else if (v.kind !== undefined && v.pc !== undefined) {
      // The frame of a unit: only what it may still read (js/live.blood).
      work.push(v.b);
      const live = v.u.l?.[v.pc];
      for (const i of live ?? v.v.keys()) work.push(v.v[i]);
    } else if (v instanceof Effect || v instanceof Def || v instanceof Ctor || v instanceof Task) {
      continue;
    } else if (Array.isArray(v)) {
      for (const x of v) work.push(x);
    } else for (const key in v) if (!UNREAD.has(key)) work.push(v[key]);
  }
  return found;
}

function openMailbox() {
  const mb = { open: true, submissions: [], receivers: [] };
  M.sched.mailboxes.add(mb);
  return mb;
}
/** Admit nothing more to `mb` and drop what is queued: the decisions that still wait for a reply. */
function closeMailbox(mb) {
  mb.open = false;
  const queued = mb.submissions;
  mb.submissions = [];
  return queued.filter((s) => s.from !== null && pending(s.from)).map((s) => s.from);
}

// One transition of the current task: it stages what it settles and what its fresh decision waits for, and `commit`
// publishes them together. Once an alternative settles the decision, later ones do nothing.

const coordinate = () => ({
  me: new Decision(currentTask()),
  own: null,
  settled: [],
  taken: [],
  takenBy: [],
  submit: [],
  receive: [],
  /** The mailboxes it received from or submitted to. */
  touched: [],
  join: [],
});
const open = (t, d) =>
  d === t.me ? t.own === null : pending(d) && !t.settled.some((s) => s[0] === d);

function offerReceive(t, mb, branch) {
  if (t.own !== null) return;
  t.touched.push(mb);
  for (const s of mb.submissions) {
    if (t.taken.includes(s) || (s.from !== null && (s.from === t.me || !open(t, s.from)))) continue;
    t.taken.push(s);
    t.own = { kind: W_RECEIVED, branch, value: s.value, from: s.from };
    return;
  }
  t.receive.push([mb, branch]);
}
/** Give `value` to the oldest receiver of `mb`, or queue it. `reply`: the decision waits for the reply. */
function stageSubmit(t, mb, value, reply) {
  const from = reply ? t.me : null;
  t.touched.push(mb);
  for (const r of mb.receivers) {
    if (t.takenBy.includes(r) || r[0] === t.me || !open(t, r[0])) continue;
    t.takenBy.push(r);
    t.settled.push([r[0], { kind: W_RECEIVED, branch: r[1], value, from }]);
    return;
  }
  t.submit.push([mb, { value, from }]);
}
function offerJoin(t, task, branch) {
  if (t.own !== null) return;
  if (task.exit !== EX_NONE) t.own = { kind: W_JOINED, branch, value: task.value, exit: task.exit };
  else t.join.push([task, branch]);
}

/** Publish the transition: what the task goes on with, or null if it now waits. A requested cancellation withdraws it. */
function commit(t) {
  if (t.own === null && takeCancellation(t.me.task)) return { kind: W_CANCELLED };
  return publish(t, true);
}
function publish(t, waits) {
  const parks = waits && t.own === null;
  for (const mb of t.touched) {
    if (t.taken.length > 0) mb.submissions = mb.submissions.filter((s) => !t.taken.includes(s));
    if (t.takenBy.length > 0) mb.receivers = mb.receivers.filter((r) => !t.takenBy.includes(r));
  }
  for (const [mb, s] of t.submit) if (s.from === null || parks) mb.submissions.push(s);
  for (const [d, wake] of t.settled) settleWait(d, wake);
  const { task } = t.me;
  task.decision = t.me;
  if (parks) {
    for (const [mb, branch] of t.receive) mb.receivers.push([t.me, branch]);
    for (const [other, branch] of t.join) other.joiners.push([t.me, branch]);
    task.state = TS_PARKED;
    M.sched.current = null;
  }
  // A queue keeps nothing withdrawn from before it was last used. Other queues aren't looked at: a run can have many
  // actors.
  for (const mb of t.touched) {
    mb.receivers = mb.receivers.filter((r) => pending(r[0]));
    mb.submissions = mb.submissions.filter((s) => s.from === null || pending(s.from));
  }
  flush();
  return t.own;
}

// --- tasks (tasks.blood) ------------------------------------------------------------------------------

const betweenTurns = () => M.sched !== null && M.sched.current === null;

/** Make the running code the root task, once. */
function ensureTasks() {
  if (M.sched !== null) return;
  M.sched = new Sched();
  M.sched.root = spawn("0", null, null);
  nextTurn();
}

/** Put what the machine holds of the task into it; none is current then. */
function parkRegisters(task) {
  const { k, depth, ctx, prompt, pending, cancel_requested } = M;
  const { span, asked } = M.trace ?? { span: 0, asked: 0 };
  task.fiber = { k, depth, ctx, prompt, mode: STOPPED, pending, cancel_requested, span, asked };
  clearRegisters();
}
function clearRegisters() {
  M.k = null;
  M.depth = 0;
  M.ctx = null;
  M.prompt = null;
  M.val = $U;
  M.t_val = $U;
  M.t_to = null;
  M.mode = STOPPED;
  M.pending = null;
  M.cancel_requested = false;
  if (M.trace !== null) {
    M.trace.span = 0;
    M.trace.asked = 0;
  }
}

/** Start the next turn. False: no task can run. */
function switchTask() {
  const task = nextTurn();
  if (task === null) return false;
  const f = task.fiber;
  M.k = f.k;
  M.depth = f.depth;
  M.ctx = f.ctx;
  M.prompt = f.prompt;
  M.mode = f.mode;
  M.val = $U;
  M.pending = f.pending;
  M.cancel_requested = f.cancel_requested;
  if (M.trace !== null) {
    M.trace.span = f.span;
    M.trace.asked = f.asked;
  }
  const w = task.resume;
  task.resume = null;
  // Before what it waited for: that could begin a release, which isn't cut short.
  if (takeCancellation(task)) {
    cancelCurrent(task);
    return true;
  }
  if (w === null) return true;
  const top = M.k;
  switch (w.kind) {
    case W_VALUE:
      forgetWaits(task);
      if (M.trace !== null) traceAsked(w.value);
      //#if kind WAIT
      if (top !== null && top.kind === WAIT) {
        wakeWait(top, w.branch, w.value);
        break;
      }
      //#end
      if (M.pending !== null) answer(w.value);
      // An actor's reply.
      else give(w.value);
      break;
    case W_RECEIVED:
    case W_JOINED:
      //#if kind ACTOR
      if (
        top !== null &&
        (top.kind === ACTOR_SERVE || (top.kind === ACTOR && top.phase === PH_STARTING))
      ) {
        wakeActor(w);
        break;
      }
      //#end
      if (w.kind !== W_JOINED) throw internal("unexpected mailbox delivery");
      joined(w, -1);
      break;
    case W_SETTLED:
      give($U);
      break;
    default:
      cancelCurrent(task);
  }
  return true;
}

/** Give the operation that waits on the host its answer. */
function answer(v) {
  if (M.trace !== null) traceAsked(v);
  const { capture } = M.pending;
  M.pending = null;
  giveChecked(v, capture);
}

/** Withdraw what `task` still waits on the host for. */
function forgetWaits(task) {
  const s = M.sched;
  if (s.host.length === 0) return;
  for (const w of s.host) if (w.decision.task === task) s.withdrawn.push(w.id);
  s.host = s.host.filter((w) => w.decision.task !== task);
}
/** The current task was cancelled: withdraw its request and unwind it. */
function cancelCurrent(task) {
  forgetWaits(task);
  if (M.trace !== null) traceUnasked(TO_CANCELLED, "");
  M.pending = null;
  transfer(TR_CANCEL, $U, 0);
}

function issue(decision, branch, effect, op, args) {
  const s = M.sched;
  const id = s.requests++;
  s.host.push({ id, decision, branch });
  s.issued.push({
    id,
    task: decision.task.path,
    effect,
    op,
    args,
    span: M.trace === null ? 0 : M.trace.asked,
  });
}
/** The current task's operation reached the host: it waits. */
function suspendTask() {
  const task = currentTask();
  const t = coordinate();
  // Cancelled before it could wait: the request is never issued.
  if (commit(t) !== null) return cancelCurrent(task);
  issue(t.me, 0, M.pending.effect, M.pending.op, M.pending.args);
  parkRegisters(task);
}

/** Go on with what a join observes. */
function joined(w, site) {
  if (w.exit === EX_SUCCESS) return give(w.value);
  if (w.exit === EX_FAILURE) return give($Err(w.value));
  // An acquire can't finish without the value. Whoever cancelled that task has asked this one to stop too.
  if (M.cancel_requested && !within(M.k, RELEASE)) {
    M.cancel_requested = false;
    return transfer(TR_CANCEL, $U, 0);
  }
  // Its sibling failed, which cancelled it. The owner of the scope leaves the callback with that failure.
  let failed = null;
  for (let f = findScope(M.k); f !== null; f = findScope(f.b))
    if (f.scope.failures.length > 0) failed = f.scope;
  if (failed !== null) return transfer(TR_SCOPE, $U, failed);
  // The host gave up on that task, and both belong to an acquire (§9.7): this one can't go on either.
  if (!within(M.k, RELEASE)) {
    M.sched.current.cancel = CN_DELIVERED;
    return transfer(TR_CANCEL, $U, 0);
  }
  throw trap("control", "Joined a task that was cancelled; it has no value (provisional)", site);
}

function taskScope(f, data, site) {
  ensureTasks();
  const scope = openScope(false);
  push({ kind: TASK_SCOPE, scope, data, closing: false, next: null });
  call(
    f,
    f instanceof $Fn && f.n === 1 ? [new Builtin("task scope", "task scope", 0, scope)] : [],
    site,
    true,
  );
}

/** The first `TASK_SCOPE` frame from `top` down, or null. */
function findScope(top) {
  let f = top;
  while (f !== null && f.kind !== TASK_SCOPE) f = f.b;
  return f;
}
/** The open scope of the current task that `target` is, or the innermost one if it is -1. */
function scopeNamed(target, member, site) {
  if (target === -1) {
    const f = findScope(M.k);
    if (f === null)
      throw trap("control", `Task.${member} outside a Task.scope of the current task`, site);
    return f.scope;
  }
  if (!target.open || target.owner !== M.sched.current)
    throw trap(
      "control",
      `tasks.${member} on a scope that has closed or belongs to another task`,
      site,
    );
  return target;
}

/** `Task.Fork(f)`, in the innermost scope if `target` is -1. With `data` it succeeds with an `Err` too. */
function taskFork(target, f, data, site) {
  const scope = scopeNamed(target, "Fork", site);
  const task = forkInto(scope, forkedFiber({ kind: TASK_START, f }, data));
  if (M.trace !== null) traceFork(task, null);
  give(new Builtin("task", "task", 0, task));
}
/** What a new task starts with: a base under the frame `start`, in the handler context of the fork. */
function forkedFiber(start, data) {
  start.b = { kind: TASK_BASE, b: null, data };
  return {
    k: start,
    depth: 2,
    ctx: M.ctx,
    prompt: null,
    mode: RETURN,
    pending: null,
    cancel_requested: false,
    span: 0,
    asked: 0,
  };
}

/** `v.name` of a task handle or a scope. */
function taskMember(v, name, site) {
  if (v.what === "task" && name === "Join") return wait(() => joinTask(v.id, site));
  if (v.what === "task scope" && (name === "Fork" || name === "#Fork"))
    return new Builtin("fork", "Task.Fork", 1, v.id, name === "#Fork");
  //#if $delegateMember
  if (v.what === "task scope" && name === "#Delegate")
    return new Builtin("delegate", "Task.Delegate", 2, v.id);
  //#end
  if (v.what === "resolve" && name === "Waiting") return v.id.state === TS_DELEGATED;
  throw trap("unknown-operation", `A ${v.name} has no member ${name}`, site);
}
function joinTask(target, site) {
  const task = currentTask();
  const t = coordinate();
  if (target.state === TS_GONE) throw trap("control", "Joined a task whose scope has closed", site);
  offerJoin(t, target, 0);
  const w = commit(t);
  if (w === null) return parkRegisters(task);
  if (w.kind === W_JOINED) return joined(w, site);
  cancelCurrent(task);
}

/** The callback of `scope` finished: wait for the children, then go on with `next`. */
function closeTasks(scope, next) {
  // Leaving early cancels the children first.
  const failed = next.kind === NX_VALUE && isVariantOf(next.a, $ERR);
  if (failed || next.kind !== NX_VALUE) cancelScope(scope);
  const task = currentTask();
  const failures = closeScope(scope);
  if (failures === null) {
    push({ kind: TASK_SCOPE, scope, data: false, closing: true, next });
    return parkRegisters(task);
  }
  // The first failure of a child is the scope's result; the others are secondary causes.
  const result = next.kind === NX_VALUE && !failed && failures.length > 0;
  for (const e of result ? failures.slice(1) : failures) M.causes.push(e);
  if (next.kind !== NX_VALUE) return proceed(next);
  give(result ? $Err(failures[0]) : isResult(next.a) ? next.a : $Ok(next.a));
}

/** The current task's callback returned `v`: `Err(e)` is a failure. */
const exitTask = (v) => (isVariantOf(v, $ERR) ? endTask(EX_FAILURE, v._0) : endTask(EX_SUCCESS, v));
function endTask(exit, v) {
  exitCurrent(exit, v);
  clearRegisters();
}

/** Defect number `d` ends the run: the first is the outcome, and every task runs its cleanup first. */
function failTasks(d) {
  const s = M.sched;
  if (s.failing !== null) defectCause(d);
  else s.failing = d;
  s.inbox.push({ decision: null });
}
/** The run ends with `M.defect`: an earlier defect of a forked task stays the outcome. */
function keepPrimary() {
  if (M.sched === null || M.sched.failing === null) return;
  const d = M.sched.failing;
  M.sched.failing = null;
  M.defects.push(M.defect);
  defectCause(M.defects.length - 1);
  M.defect = M.defects[d];
}

// --- waiting for one of several (wait.blood) ------------------------------------------------------------

const WAIT_SLEEP = 0;
const WAIT_CHOOSE = 2;
const WAIT_MAPPED = 3;

/** The alternatives of a `Wait` request, depth first, each with its transforms, innermost first. */
function flatten(root, site) {
  const out = [];
  const work = [{ node: root, transforms: [] }];
  while (work.length > 0) {
    const { node, transforms } = work.pop();
    if (!(node instanceof Request) || !node.effect.wait)
      throw trap(
        "type-mismatch",
        `A Wait choice holds ${show(node)}, which is not a Wait request`,
        site,
      );
    const [a, b] = node.args;
    if (node.op === WAIT_CHOOSE) {
      if (!(a instanceof $List))
        throw trap("type-mismatch", "Wait.Choose expects a list of Wait requests", site);
      for (let i = a.a.length - 1; i >= 0; i--) work.push({ node: a.a[i], transforms });
    } else if (node.op === WAIT_MAPPED) work.push({ node: a, transforms: [b, ...transforms] });
    else {
      if (node.op === WAIT_SLEEP && !($isInt(a) && a >= 0))
        throw trap("type-mismatch", "Wait.Sleep expects a non-negative number of seconds", site);
      out.push({ node, transforms });
    }
  }
  return out;
}
function invokeWait(request, site) {
  if (linkInstallation(resolveLink("Wait")) !== null) {
    throw trap(
      "control",
      "Wait.Choose and Wait.Map are served by the host's provider; an installed Wait implementation cannot serve them (provisional, §9.5.2)",
      site,
    );
  }
  const branches = flatten(request, site);
  ensureTasks();
  if (M.trace !== null)
    M.trace.asked = traceOp(request.effect, request.op, request.args, null, false);
  const task = currentTask();
  const t = coordinate();
  if (commit(t) !== null) return cancelCurrent(task);
  branches.forEach(({ node }, i) => issue(t.me, i, node.effect, node.op, node.args));
  push({ kind: WAIT, chains: branches.map((x) => x.transforms) });
  parkRegisters(task);
}
/** Alternative `branch` won with `value`: run its transforms. */
function wakeWait(f, branch, value) {
  const chain = f.chains[branch];
  pop();
  for (let i = chain.length - 1; i >= 0; i--) push({ kind: WAIT_MAP, f: chain[i] });
  give(value);
}

// --- actors (actors.blood) ---------------------------------------------------------------------------------
//
// `actor(implementation, f)` forks an owner task, which installs the implementation and serves calls one at a time,
// while the installing task runs `f` with a capability whose requests go to the owner's mailbox. When `f` returns, the
// owner stops after the calls already queued; leaving `f` early cancels it.

const PH_STARTING = 0;
const PH_RUNNING = 1;
const PH_CLOSING = 2;

function startActor(config, f, site) {
  const def = configDef(config);
  if (def === null)
    throw trap(
      "type-mismatch",
      `actor expects a configured implementation, got ${show(config)}`,
      site,
    );
  if (!def.machine && (def.done !== null || def.explicit)) {
    throw trap(
      "unsupported",
      `actor runs implementations whose clauses return their answers; ${describeDef(def)} has an explicit continuation or completion clause (§9.4.2, provisional)`,
      site,
    );
  }
  ensureTasks();
  const task = currentTask();
  const scope = openScope(true);
  const service = { calls: openMailbox(), stop: openMailbox(), ready: openMailbox() };
  const owner = forkInto(scope, forkedFiber({ kind: ACTOR_START, config, service }, false));
  if (M.trace !== null) traceFork(owner, def);
  // Wait for the owner's ready signal, or its exit if setup fails.
  const t = coordinate();
  offerReceive(t, service.ready, 0);
  offerJoin(t, owner, 1);
  const w = commit(t);
  push({ kind: ACTOR, scope, service, phase: PH_STARTING, def, f, proxy: null, next: null });
  continueWait(task, w);
}
/** A decision of the current task was committed with an actor's frame on top. */
function continueWait(task, w) {
  if (w === null) return parkRegisters(task);
  if (w.kind === W_CANCELLED) return cancelCurrent(task);
  wakeActor(w);
}
function wakeActor(w) {
  const f = pop();
  if (f.kind === ACTOR_SERVE) {
    // The stop signal: the service ends, and the installation with it.
    if (w.branch !== 0) return give($U);
    push({ kind: ACTOR_REPLY, to: w.from, service: f.service });
    if (M.trace !== null) traceServing(w.from);
    return perform(w.value, -1, true, null);
  }
  if (w.kind === W_RECEIVED) {
    const proxy = new Installation(f.def, null, M.ctx, $U);
    proxy.calls = f.service.calls;
    const body = f.f;
    push(Object.assign(f, { phase: PH_RUNNING, f: null, proxy }));
    const outer = M.ctx;
    push({ kind: REBIND, ctx: outer });
    M.ctx = link(proxy, null, outer);
    return call(body, [], -1, true);
  }
  // The owner exited before it was ready: its setup failed.
  const failures = closeScope(f.scope);
  if (failures === null) throw internal("an actor's scope outlived its owner");
  closeService(f.service);
  for (const e of failures.slice(1)) M.causes.push(e);
  if (w.exit === EX_FAILURE) return failWith(w.value);
  if (w.exit === EX_CANCELLED) return transfer(TR_CANCEL, $U, 0);
  throw internal("an actor's owner ended before it was ready");
}

/** On the owner: the installation is there. Tell the installing task, and serve. */
function actorReady(service) {
  signal(service.ready);
  serve(service);
}
function signal(mb) {
  const t = coordinate();
  stageSubmit(t, mb, $U, false);
  publish(t, false);
}
/** On the owner: wait for the next call, or the stop signal once no call is queued. */
function serve(service) {
  const task = currentTask();
  const t = coordinate();
  offerReceive(t, service.calls, 0);
  offerReceive(t, service.stop, 1);
  const w = commit(t);
  push({ kind: ACTOR_SERVE, service });
  continueWait(task, w);
}
/** On a caller: send the request to the actor and wait for its reply. */
function callActor(calls, effect, op, args, site, capture) {
  const task = currentTask();
  const t = coordinate();
  if (!calls.open) throw trap("inactive-installation", "The actor has shut down", site);
  stageSubmit(t, calls, new Request(effect, op, args), true);
  const w = commit(t);
  push({ kind: ACTOR_CALL, capture });
  if (w === null) return parkRegisters(task);
  if (w.kind === W_CANCELLED) return cancelCurrent(task);
  throw internal("an actor call settled before its reply");
}

/** The `ACTOR` frame on top is left: stop the service after the queued calls, or cancel it, and wait for the owner. */
function leaveActor(next) {
  const f = pop();
  const { scope, service } = f;
  const early = next.kind !== NX_VALUE;
  // The owner exited: go on where the frame was going.
  if (f.phase === PH_CLOSING && !early) return closeActor(scope, service, f.next);
  if (f.phase === PH_RUNNING) f.proxy.active = false;
  if (early) cancelScope(scope);
  else signal(service.stop);
  // A call queued now comes from a task that is itself being cancelled.
  for (const d of closeMailbox(service.calls)) {
    requestCancel(d.task);
    flush();
  }
  closeActor(scope, service, next);
}
/** The actor's owner exited, and nothing can call it. */
function closeService(service) {
  for (const mb of [service.calls, service.stop, service.ready]) M.sched.mailboxes.delete(mb);
}
function closeActor(scope, service, next) {
  const task = currentTask();
  const failures = closeScope(scope);
  if (failures === null) {
    push({ kind: ACTOR, scope, service, phase: PH_CLOSING, def: null, f: null, proxy: null, next });
    return parkRegisters(task);
  }
  closeService(service);
  for (const e of failures) M.causes.push(e);
  proceed(next);
}

// --- what a traced run tells the host (trace.blood) -----------------------------------------------------------

const TO_OK = "ok";
const TO_ERROR = "error";
const TO_DEFECT = "defect";
const TO_CANCELLED = "cancelled";
const TO_ABANDONED = "abandoned";

class Trace {
  constructor(values, skip) {
    this.values = values;
    this.skip = new Set(skip);
    /** The span the running code is in; 0 is the run. */
    this.span = 0;
    /** The span of the operation that the current task waits for, or 0. */
    this.asked = 0;
    /** Set for the clause an actor runs next, which goes on in the caller's span. */
    this.serving = false;
    this.caller = 0;
    this.numbered = 0;
    this.events = [];
  }
}
const runningPath = () =>
  M.sched !== null && M.sched.current !== null ? M.sched.current.path : "0";

/** An operation starts, answered by `def`, by its actor, or by the host (null). Its span, or 0 if it is skipped. */
function traceOp(effect, op, args, def, actor) {
  const t = M.trace;
  const span = ++t.numbered;
  if (t.skip.has(effect.name)) return 0;
  const by = def === null ? "host" : actor ? `actor ${written(def.name)}` : describeDef(def);
  t.events.push({
    start: span,
    parent: t.span,
    task: runningPath(),
    effect: effect.name,
    op: effect.ops[op].name,
    by,
    ...(t.values ? { args } : {}),
  });
  return span;
}
function traceFork(task, def) {
  const t = M.trace;
  const span = ++t.numbered;
  t.events.push({
    start: span,
    parent: t.span,
    task: task.path,
    ...(def === null ? {} : { actor: written(def.name) }),
  });
  task.fiber.span = span;
  task.span = span;
}
function traceEnd(span, outcome, error, value) {
  if (span === 0) return;
  M.trace.events.push({
    end: span,
    outcome,
    ...(error === undefined || error === "" ? {} : { error }),
    ...(M.trace.values && value !== undefined ? { value } : {}),
  });
}
const errorName = (v) => ($isErr(v) ? v.k.tag : "");
function traceAnswer(span, v) {
  if (isVariantOf(v, $ERR)) traceEnd(span, TO_ERROR, errorName(v._0), v._0);
  else traceEnd(span, TO_OK, "", v);
}
/** `span` ends because the control transfer under way leaves it. */
function traceLeft(span) {
  if (M.t_kind === TR_CANCEL) traceEnd(span, TO_CANCELLED);
  else if (M.t_kind === TR_DEFECT) traceEnd(span, TO_DEFECT, M.defects[M.t_id].code);
  else traceEnd(span, TO_ABANDONED);
}
/** The operation that the current task waits for, if any, ends: with an answer, */
function traceAsked(v) {
  const span = M.trace.asked;
  M.trace.asked = 0;
  traceAnswer(span, v);
}
/** or without one. */
function traceUnasked(outcome, error) {
  const span = M.trace.asked;
  M.trace.asked = 0;
  traceEnd(span, outcome, error);
}
/** The clause of frame `f` runs its operation; `prompt` is null when it does so in place. */
function traceClause(f, prompt, args) {
  const t = M.trace;
  f.around = prompt !== null ? prompt.span : t.span;
  if (t.serving) {
    // The caller waits for the reply, which ends its span.
    f.span = 0;
    t.serving = false;
    if (t.caller !== 0) t.span = t.caller;
    return;
  }
  const { def } = f.inst;
  f.span = traceOp(def.effect, f.op, args, def, false);
  if (f.span !== 0) t.span = f.span;
}
/** The span that ends with the clause of `f`; 0 if its continuation already got the answer. */
const clauseSpan = (f) => (f.explicit && f.k.state === RESUMED ? 0 : f.span);
function traceAbandon(f) {
  traceLeft(clauseSpan(f));
  M.trace.span = f.around;
}
function traceRaise(f, error) {
  traceEnd(clauseSpan(f), TO_ERROR, errorName(error), error);
  M.trace.span = f.around;
}
function tracePassed(f) {
  traceEnd(clauseSpan(f), TO_ABANDONED);
  M.trace.span = f.around;
}
/** The continuation `k` is dropped without cleanup: what was open in it ends. */
function traceDropped(k) {
  for (const f of framesOf(k)) if (f.kind === CLAUSE) traceEnd(clauseSpan(f), TO_ABANDONED);
}
function traceExit(task, exit, v) {
  const { span } = task;
  task.span = 0;
  if (exit === EX_FAILURE) traceEnd(span, TO_ERROR, errorName(v), v);
  else if (exit === EX_CANCELLED) traceEnd(span, TO_CANCELLED);
  else traceEnd(span, TO_OK, "", v);
}
function traceServing(from) {
  M.trace.serving = true;
  M.trace.caller = from !== null && pending(from) ? from.task.fiber.asked : 0;
}

// --- the host's side (host.blood, embed/) -----------------------------------------------------------------
//
// A program is `{ metered, artifact, effects, entries, types, errors, sets, declared, sites }`, as program.blood writes
// it. A type there is
// - null: Unit; `{ text }`: one that is not checked;
// - a string: a named type without arguments; `[name, ...arguments]`: one with;
// - `{ tuple }`, `{ union }`, or `{ record, open }`, whose fields are `[name, type]`.

/** A value of a tuple, on the host's side. */
class Tuple {
  constructor(items) {
    this.items = Object.freeze([...items]);
    Object.freeze(this);
  }
}
/** A value of a union, an option, a result or an error (`family` is `error` then). */
class Variant {
  constructor(family, tag, fields = []) {
    this.family = family;
    this.tag = tag;
    this.fields = Object.freeze([...fields]);
    Object.freeze(this);
  }
}
class RecordValue {
  constructor(fields) {
    this.fields = Object.freeze(
      Object.assign(
        Object.create(null),
        Symbol.iterator in fields ? Object.fromEntries(fields) : fields,
      ),
    );
    Object.freeze(this);
  }
}
class RangeValue {
  constructor(first, last) {
    this.first = first;
    this.last = last;
    Object.freeze(this);
  }
}
/** A value the host can't use: its text. */
class Opaque {
  constructor(text) {
    this.text = text;
    Object.freeze(this);
  }
  toString() {
    return this.text;
  }
}
/** A value of the host as Telos writes it. */
const display = (root) => textOf(root, displayPart);
function displayPart(v, put) {
  if (v === H.UNIT) return "()";
  if (typeof v === "string") return quote(v);
  if (typeof v === "number") return showFloat(v);
  if (Array.isArray(v)) return put("[", v, "]");
  if (v instanceof H.Tuple) return put("(", v.items, ")");
  if (v instanceof H.RangeValue) return `${v.first}..${v.last}`;
  if (v instanceof H.Opaque) return v.text;
  if (v instanceof H.RecordValue) {
    const names = Object.keys(v.fields);
    return names.length > 0 ? put("{ ", Object.values(v.fields), " }", names) : "{}";
  }
  if (v instanceof H.Variant)
    return v.fields.length > 0 ? put(`${sourceName(v.tag)}(`, v.fields, ")") : sourceName(v.tag);
  return String(v);
}
/**
 * What the host's values are made of: a BigInt is an Int, a number a Float, an array a List. A host with classes of
 * its own for the rest gives them to `Program.use`.
 */
let H = {
  UNIT: Object.freeze({ toString: () => "()" }),
  Tuple,
  Variant,
  RecordValue,
  RangeValue,
  Opaque,
};

/** Why a host value can't enter the program. */
class Refused {
  constructor(message) {
    this.message = message;
  }
}
/** What went wrong with a call or a run. */
class TelosFailure extends Error {
  constructor(f) {
    super(f.message);
    this.name = "TelosFailure";
    /** `host` when the host broke the program's contract, else `runtime`. */
    this.kind = f.kind;
    this.code = f.code;
    this.failure = f;
  }
}
function failure(phase, code, message, site) {
  const limitation = code === "unsupported";
  const reason = phase === "host" ? "host" : limitation ? "unsupported" : "failed";
  const place = P !== null && site >= 0 ? P.sites(site) : {};
  const diagnostic = { phase, severity: "error", code, message, ...place };
  const loc =
    place.line === undefined
      ? {}
      : { loc: { line: place.line, col: place.col }, origin: place.origin };
  return new TelosFailure({
    kind: phase,
    reason,
    limitation,
    code,
    message,
    ...loc,
    diagnostics: [diagnostic],
  });
}
/** The program this file is for, which program.blood writes. */
let P = null;
/** The places in the source by number: where each starts, and where it ends. */
function $sites(all, files) {
  if (files === undefined)
    return (i) =>
      all[2 * i] === undefined ? {} : { span: { start: all[2 * i], end: all[2 * i + 1] } };
  return (i) => {
    const [file, start, end, line, col] = all.slice(5 * i, 5 * i + 5);
    return file === undefined ? {} : { origin: files[file], span: { start, end }, line, col };
  };
}
const refuse = (message) => failure("host", "host-call", message, -1);
const failed = (d) => failure(d.phase, d.code, d.message, d.site);

const MAX_EXPANSION = 64;
const ctorNames = { Ok: 1, Err: 1, Some: 1, None: 0 };

/** The constructor that `v`, a host's variant of `n` fields, names. */
function ctorOf(family, tag, n) {
  let kind = F_NAMED;
  let arity;
  if (family === "Result" || family === "Option") {
    kind = family === "Result" ? F_RESULT : F_OPTION;
    if ((family === "Result") === (tag === "Ok" || tag === "Err") && Object.hasOwn(ctorNames, tag))
      arity = ctorNames[tag];
  } else if (family === "error") {
    kind = F_ERROR;
    if (!Object.hasOwn(P.errors, tag)) throw new Refused(`No error named ${tag}`);
    arity = P.errors[tag].length;
  } else {
    const alts = Object.hasOwn(P.types, family) ? P.types[family].union : undefined;
    if (alts === undefined) throw new Refused(`No union named ${family} takes host values`);
    arity = alts.find((a) => Array.isArray(a) && a[0] === tag)?.[1].length;
  }
  if (arity === undefined) throw new Refused(`No constructor ${tag} in ${family}`);
  if (arity !== n) throw new Refused(`${tag} takes ${arity} field(s), got ${n}`);
  return $ctor(kind, kind === F_ERROR ? "error" : family, tag, n);
}

/** The program's value for the host's `value`. */
function inward(value) {
  const root = [];
  // A deep value does not overflow the stack.
  const work = [];
  const convert = (v, into, at) => {
    switch (typeof v) {
      case "bigint":
        into[at] = $int(v);
        return;
      case "string":
        if (v.isWellFormed !== undefined && !v.isWellFormed())
          throw failure("host", "malformed-request", "A string holds half a surrogate pair", -1);
        into[at] = v;
        return;
      case "boolean":
        into[at] = v;
        return;
      case "number":
        if (!Number.isFinite(v)) throw new Refused(`A Float must be finite, got ${showFloat(v)}`);
        into[at] = new $Float(v);
        return;
    }
    if (v === H.UNIT) into[at] = $U;
    else if (v instanceof H.RangeValue) into[at] = new $Range($int(v.first), $int(v.last));
    else if (v instanceof H.Opaque)
      throw new Refused(`An opaque value cannot be passed to a Telos program: ${v.text}`);
    else {
      let items;
      let make;
      if (Array.isArray(v)) {
        items = v;
        make = (parts) => new $List(parts, 0);
      } else if (v instanceof H.Tuple) {
        items = v.items;
        make = tupleOf;
      } else if (v instanceof H.Variant) {
        items = v.fields;
        const c = ctorOf(v.family, v.tag, items.length);
        make = (parts) => {
          if (c === $ERR && !$isErr(parts[0]))
            throw new Refused(`Err carries a declared error, got ${show(parts[0])}`);
          return variant(c, parts);
        };
      } else if (v instanceof H.RecordValue) {
        const names = Object.keys(v.fields);
        items = names.map((x) => v.fields[x]);
        make = (parts) => recordOf(parts.map((x, i) => [names[i], x]));
      } else
        throw new Refused(
          `Telos has no type for ${v === null || v === undefined ? v : `a JS ${typeof v}`}`,
        );
      const parts = [];
      work.push(() => {
        into[at] = make(parts);
      });
      for (let i = items.length - 1; i >= 0; i--) work.push(() => convert(items[i], parts, i));
    }
  };
  convert(value, root, 0);
  while (work.length > 0) work.pop()();
  return root[0];
}

const isOpaque = (v) =>
  v instanceof $V
    ? v.k.tag.startsWith("#")
    : !(
        v === $U ||
        v instanceof $Tuple ||
        v instanceof $List ||
        v instanceof $Rec ||
        v instanceof $Range ||
        v instanceof $Float
      );

/** The host's value for the program's `value`. A function or the like comes out as its text. */
function outward(value) {
  const root = [];
  const work = [];
  const convert = (v, into, at) => {
    if (typeof v !== "object") into[at] = typeof v === "number" ? BigInt(v) : v;
    else if (v === $U) into[at] = H.UNIT;
    else if (isOpaque(v)) into[at] = new H.Opaque(show(v));
    else if (v instanceof $Float) into[at] = v.v;
    else if (v instanceof $Range) into[at] = new H.RangeValue(BigInt(v._0), BigInt(v._1));
    else {
      let items;
      let make;
      if (v instanceof $List) {
        items = v.a;
        make = Object.freeze;
      } else if (v instanceof $Rec) {
        items = v.names.map((x) => v["$" + x]);
        make = (parts) => new H.RecordValue(parts.map((x, i) => [v.names[i], x]));
      } else {
        items = Array.from({ length: v instanceof $V ? v.k.n : v.size }, (_, i) => v["_" + i]);
        make = (parts) =>
          v instanceof $V ? new H.Variant(v.k.family, v.k.tag, parts) : new H.Tuple(parts);
      }
      const parts = [];
      work.push(() => {
        into[at] = make(parts);
      });
      for (let i = items.length - 1; i >= 0; i--) work.push(() => convert(items[i], parts, i));
    }
  };
  convert(value, root, 0);
  while (work.length > 0) work.pop()();
  return root[0];
}

/** A type as written. */
function showType(ty) {
  if (ty === null) return "()";
  if (typeof ty === "string") return ty;
  if (Array.isArray(ty)) return `${ty[0]}<${ty.slice(1).map(showType).join(", ")}>`;
  if (ty.tuple !== undefined) return `(${ty.tuple.map(showType).join(", ")})`;
  if (ty.union !== undefined) return ty.union.map(showType).join(" | ");
  if (ty.record !== undefined) {
    const parts = ty.record.map(([name, t]) => `${name}: ${showType(t)}`);
    if (ty.open !== undefined) parts.push(`..${ty.open}`);
    return `{ ${parts.join(", ")} }`;
  }
  return ty.text;
}
/** `ty` with the type parameters replaced. One without an argument can be any type. */
function substitute(ty, params, args) {
  if (ty === null || params.length === 0) return ty;
  if (typeof ty === "string") {
    // A later parameter of the same name hides an earlier one.
    const i = params.lastIndexOf(ty);
    return i < 0 ? ty : i < args.length ? args[i] : { text: "_" };
  }
  const all = (ts) => ts.map((t) => substitute(t, params, args));
  if (Array.isArray(ty)) return [ty[0], ...all(ty.slice(1))];
  if (ty.tuple !== undefined) return { tuple: all(ty.tuple) };
  if (ty.union !== undefined) return { union: all(ty.union) };
  if (ty.record !== undefined)
    return { ...ty, record: ty.record.map(([name, t]) => [name, substitute(t, params, args)]) };
  return ty;
}

const SCALAR = {
  Int: $isInt,
  BigInt: $isInt,
  Float: (v) => v instanceof $Float,
  Bool: (v) => typeof v === "boolean",
  String: (v) => typeof v === "string",
  Unit: (v) => v === $U,
};

/** Check that `value` has type `ty`. `deep`: follow the program's declarations too. */
function conforms(type, value, what, deep) {
  const work = [{ ty: type, error: false, v: value, depth: 0 }];
  const expected = (text, v) => new Refused(`Expected ${text} for ${what}, got ${show(v)}`);
  const check = (ty, v, depth = 0) =>
    work.push({ ty: ty === undefined ? null : ty, error: false, v, depth });
  while (work.length > 0) {
    const { ty, error, v, depth } = work.pop();
    if (error) {
      conformsError(ty, v, expected, check);
      continue;
    }
    if (ty === null) {
      if (v !== $U) throw expected("Unit", v);
      continue;
    }
    const named = typeof ty === "string" || Array.isArray(ty);
    if (!named) {
      if (ty.tuple !== undefined) {
        if (!(v instanceof $Tuple) || v.size !== ty.tuple.length)
          throw expected(`a ${ty.tuple.length}-tuple`, v);
        ty.tuple.forEach((t, i) => check(t, v["_" + i]));
      } else if (ty.record !== undefined) {
        if (!(v instanceof $Rec)) throw expected("a record", v);
        for (const [name, t] of ty.record) {
          if (!v.names.includes(name))
            throw new Refused(`Expected field ${name} in ${what}, got ${show(v)}`);
          check(t, v["$" + name]);
        }
        if (ty.open === undefined) {
          const extra = v.names.find((x) => !ty.record.some((f) => f[0] === x));
          if (extra !== undefined)
            throw new Refused(`Unexpected field ${extra} in ${what}, got ${show(v)}`);
        }
      } else if (ty.text !== "_") throw expected(ty.text, v); // A function: no host has one.
      continue;
    }
    const name = typeof ty === "string" ? ty : ty[0];
    const args = typeof ty === "string" ? [] : ty.slice(1);
    if (deep && Object.hasOwn(FIXED, name)) {
      const w = FIXED[name];
      if (!$isInt(v) || !holds(w, v)) throw expected(`${name} (${lowest(w)} to ${highest(w)})`, v);
    } else if (Object.hasOwn(SCALAR, name)) {
      if (!SCALAR[name](v)) throw expected(name, v);
    } else if (name === "Range" && deep) {
      if (!(v instanceof $Range)) throw expected(name, v);
    } else if (name === "List" && args.length === 1) {
      if (!(v instanceof $List)) throw expected("a List", v);
      for (const x of v.a) check(args[0], x);
    } else if (deep) {
      if (name === "Never") throw new Refused(`No value has type Never (${what})`);
      const mismatch = () => {
        const of =
          !(v instanceof $V) || v.k.kind < F_ERROR
            ? ""
            : v.k.kind === F_ERROR
              ? " (an error)"
              : ` of ${v.k.family}`;
        return new Refused(`Expected ${showType(ty)} for ${what}, got ${show(v)}${of}`);
      };
      if (name === "Option" || name === "Result") {
        if (!conformsBuiltin(name, args, v, work, check)) throw mismatch();
        continue;
      }
      // What is left is an effect or a view, which no host has.
      if (!Object.hasOwn(P.types, name)) throw expected(showType(ty), v);
      if (depth > MAX_EXPANSION)
        throw new Refused(`${showType(ty)} expands too deeply to check ${what}`);
      const d = P.types[name];
      if (d.union === undefined) check(substitute(d.alias, d.params, args), v, depth + 1);
      else if (!conformsUnion(name, args, v, what, check)) throw mismatch();
    }
  }
}
function conformsBuiltin(name, args, v, work, check) {
  if (name === "Option") {
    if (v === $NONE) return true;
    if (!isVariantOf(v, $SOME)) return false;
    check(args[0], v._0);
    return true;
  }
  if (!isResult(v)) return false;
  if (v.k === $ERR)
    work.push({ ty: args[1] === undefined ? null : args[1], error: true, v: v._0, depth: 0 });
  else check(args[0], v._0);
  return true;
}
function conformsUnion(decl, given, v, what, check) {
  if (!(v instanceof $V)) return false;
  const todo = [{ name: decl, args: given, depth: 0 }];
  while (todo.length > 0) {
    const { name, args, depth } = todo.pop();
    if (depth > MAX_EXPANSION) return false;
    const d = P.types[name];
    for (const alt of d.union) {
      if (Array.isArray(alt)) {
        const [tag, fields] = alt;
        if (v.k.kind === F_NAMED && v.k.family === name && v.k.tag === tag) {
          if (fields.length !== v.k.n)
            throw new Refused(`${tag} takes ${fields.length} field(s), got ${v.k.n} (${what})`);
          fields.forEach((t, i) => check(substitute(t, d.params, args), v["_" + i]));
          return true;
        }
      } else {
        // A union can only spread another union.
        const [name, ...more] = [substitute(alt.spread, d.params, args)].flat();
        todo.push({ name, args: more, depth: depth + 1 });
      }
    }
  }
  return false;
}
function conformsError(set, v, expected, check) {
  if (!$isErr(v)) throw expected(`an error of ${set === null ? "Never" : showType(set)}`, v);
  // The errors that the set admits; a name that is no declaration admits any.
  let any = false;
  const names = [];
  const todo = set === null ? [] : [set];
  while (todo.length > 0) {
    const x = todo.pop();
    if (x !== null && x.union !== undefined) todo.push(...x.union.slice().reverse());
    else if (typeof x !== "string") any = true;
    else if (x === "Never") continue;
    else if (Object.hasOwn(P.errors, x)) names.push(x);
    else if (Object.hasOwn(P.sets, x)) names.push(...P.sets[x]);
    else any = true;
  }
  if (!any && !names.includes(v.k.tag))
    throw expected(`an error of ${names.length === 0 ? "Never" : names.join(" | ")}`, v);
  if (Object.hasOwn(P.errors, v.k.tag))
    P.errors[v.k.tag].forEach((t, i) => i < v.k.n && check(t, v["_" + i]));
}

/** `f()`, where a refused value is the host's fault. */
function admitted(f) {
  try {
    return f();
  } catch (e) {
    throw e instanceof Refused ? refuse(e.message) : e;
  }
}

function entryNamed(name) {
  if (typeof name !== "string" || !Object.hasOwn(P.entries, name))
    throw refuse(`No function named ${name}`);
  return P.entries[name];
}

/** A run of entry `name` that is about to start. */
function begin(name, args, limits, trace) {
  const e = entryNamed(name);
  if (limits.maxScopes)
    throw refuse("A compiled program has no limit on scopes: JavaScript's heap can't be counted");
  if (limits.maxBytes !== undefined)
    throw refuse(
      "A compiled program has no limit on memory: its values are JavaScript's. Run it on the Telos runtime for one",
    );
  if (args.length !== e.params.length)
    throw refuse(`${name} expects ${e.params.length} argument(s), got ${args.length}`);
  const run = new Run(limits);
  const values = admitted(() =>
    args.map((a, i) => {
      const v = inward(a);
      const [param, ty] = e.params[i];
      if (ty !== undefined) conforms(ty, v, `argument ${param} of ${name}`, true);
      return v;
    }),
  );
  if (e.f.n !== values.length)
    throw refuse(`${name} expects ${e.f.n} argument(s), got ${values.length}`);
  if (trace !== undefined) run.trace = new Trace(trace.values ?? false, trace.skip ?? []);
  run.mode = RUN;
  run.entry = () => call(e.f, values, -1, true);
  return run;
}
/** `f()` in run `run`. */
function inRun(run, f) {
  const outer = M;
  const depth = $D;
  const fuel = $F;
  const most = $most;
  M = run;
  $most = run.max_items;
  $D = Math.min(DEEP, run.max_frames);
  try {
    return f();
  } finally {
    M = outer;
    $D = depth;
    $F = fuel;
    $most = most;
  }
}

/** One run of an entry, which the host drives with `step`, answering each request once (embed/execution.blood). */
class Live {
  constructor(id, run, granted, instances) {
    this.id = id;
    this.run = run;
    this.granted = granted;
    /** The generic effects the entry needs, with their type arguments. */
    this.instances = instances;
    /** The requests that wait on the host, in issue order. */
    this.waiting = [];
    this.issued = 0;
    this.withdrawn = [];
    this.retired = new Set();
    this.cancelled = new Set();
    /** The requests that waited when the run ended. */
    this.dropped = [];
    this.causes = null;
    this.events = [];
    this.ended = false;
  }

  step(budget) {
    if (this.ended) throw refuse("This execution has already finished");
    try {
      return inRun(this.run, () => this.advance(budget));
    } catch (e) {
      if (e instanceof TelosFailure) throw e;
      // Such as a host that called from so deep that JavaScript's stack was used up. The run's state is unknown now.
      this.finish();
      const found = failure("runtime", "internal", `The run stopped: ${e}`, -1);
      found.cause = e;
      throw found;
    }
  }
  advance(budget) {
    if (this.syncEvents()) return { status: "paused" };
    if (budget !== undefined) {
      if (!P.metered)
        throw refuse(
          "This program was compiled without step budgets; compile it with --metered to bound a step",
        );
      if (budget <= 0 && (M.mode !== STOPPED || betweenTurns())) return { status: "paused" };
    }
    $F = budget ?? Infinity;
    for (;;) {
      const out = drive();
      this.syncEvents();
      const over = out === DONE || out === CANCELLED || out === FAILED;
      const refused = this.sync(over);
      if (refused !== null) {
        if (!over) continue;
        if (out !== FAILED) {
          this.finish();
          throw refused;
        }
      }
      switch (out) {
        case PAUSED:
          return { status: "paused" };
        case DONE: {
          const value = outward(M.val);
          this.finish();
          return { status: "done", value };
        }
        case CANCELLED:
          this.finish();
          return { status: "cancelled" };
        case FAILED: {
          const e = failed(M.defect);
          this.finish();
          throw e;
        }
      }
      if (this.waiting.length === 0) throw refuse("Internal error: lost a pending request");
      return { status: "suspended", ...this.shown(this.waiting[0]) };
    }
  }

  shown(w) {
    const { effect, op, args } = w;
    const request = { effect: effect.name, op: effect.ops[op].name, args: args.map(outward) };
    return {
      token: `${this.id}:${w.index}`,
      task: w.task,
      request,
      ...(w.span === 0 ? {} : { span: w.span }),
    };
  }

  /** Number the requests issued since the last step. An operation of an effect that the host did not grant ends the run. */
  sync(over) {
    let refused = null;
    const { sched, pending, trace } = M;
    let issued = [];
    if (sched !== null) {
      issued = sched.issued;
      sched.issued = [];
    } else if (pending !== null && this.waiting.length === 0) {
      issued = [{ id: -1, task: "0", ...pending, span: trace === null ? 0 : trace.asked }];
    }
    for (const r of issued) {
      const name = r.effect.name;
      if (!this.granted.includes(name)) {
        const d = new Trap(
          "host",
          "host-call",
          `Unhandled operation ${name}.${r.effect.ops[r.op].name}: the host does not provide ${name}`,
          -1,
        );
        if (!over) refuseRequest(r.id, d);
        refused ??= failed(d);
        if (r.id !== -1) this.issued++;
        continue;
      }
      r.index = this.issued++;
      this.waiting.push(r);
    }
    this.syncWithdrawn();
    return refused;
  }
  syncWithdrawn() {
    const { sched } = this.run;
    if (sched === null) return;
    for (const id of sched.withdrawn) {
      const w = this.waiting.find((x) => x.id === id);
      if (w === undefined) continue;
      this.retired.add(w.index);
      this.withdrawn.push(this.shown(w));
      this.drop(w);
    }
    sched.withdrawn = [];
  }
  drop(w) {
    this.waiting = this.waiting.filter((x) => x !== w);
  }
  syncEvents() {
    const { trace } = this.run;
    if (trace === null || trace.events.length === 0) return false;
    for (const e of trace.events) {
      if (e.args !== undefined) e.args = e.args.map(outward);
      if (e.value !== undefined) e.value = outward(e.value);
      this.events.push(e);
    }
    trace.events = [];
    return true;
  }
  finish() {
    this.ended = true;
    this.dropped = this.waiting;
    this.waiting = [];
    this.causes = this.run.causes.map(outward);
    this.run = { sched: null, trace: null };
  }

  /** The defects and errors that cleanup raised so far beside the result. */
  pendingCauses() {
    return this.causes ?? this.run.causes.map(outward);
  }

  /** What a call did beside its answer. */
  news() {
    const out = {};
    if (this.withdrawn.length > 0) out.withdrawn = this.withdrawn;
    if (this.events.length > 0) out.events = this.events;
    this.withdrawn = [];
    this.events = [];
    return out;
  }

  /** Which request of this run `token` names. */
  index(token) {
    const m = /^\+?(\d+):\+?(\d+)$/.exec(token);
    if (m === null || Number(m[1]) > 0xffffffff || BigInt(m[2]) >> 64n !== 0n)
      throw failure("host", "malformed-request", `Malformed token ${quote(token)}`, -1);
    if (Number(m[1]) !== this.id) throw refuse("This token belongs to another execution");
    return Number(m[2]);
  }
  find(token) {
    const index = this.index(token);
    const w = this.waiting.find((x) => x.index === index);
    if (w !== undefined) return w;
    if (index >= this.issued) throw refuse("This token was not issued by this execution");
    if (this.dropped.some((x) => x.index === index))
      throw refuse("This execution has already finished");
    const how = this.cancelled.has(index)
      ? "cancelled"
      : this.retired.has(index)
        ? "withdrawn by the runtime"
        : "resumed";
    throw refuse(`This suspension token was already ${how}; a token is one-shot`);
  }
  /** The answer to `w` as the program's value, checked against the operation's type. */
  answerFor(w, answer) {
    const op = w.effect.ops[w.op];
    return admitted(() => {
      const v = inward(answer);
      const what = `answer to ${w.effect.name}.${op.name}`;
      const deep = P.declared.includes(w.effect.name);
      if (op.params === undefined) {
        conforms(op.answer, v, what, deep);
        return v;
      }
      // A request does not say which it is for, if the entry needs the effect for several types.
      const given = this.instances.filter((x) => x[0] === w.effect.name).map((x) => x.slice(1));
      if (given.length === 0) given.push([]);
      let refused;
      for (const args of given) {
        try {
          conforms(substitute(op.answer, op.params, args), v, what, deep);
          return v;
        } catch (e) {
          refused ??= e;
        }
      }
      throw refused;
    });
  }
  complete(token, answer) {
    const w = this.find(token);
    const v = this.answerFor(w, answer);
    inRun(this.run, () => answerRequest(w.id, v));
    this.drop(w);
    this.syncWithdrawn();
    this.syncEvents();
  }
  /** Answer several requests at once: of the alternatives of one `Wait`, the first in its order wins. */
  completeTogether(answers) {
    for (const { token } of answers) this.index(token);
    const all = answers.map(({ token, answer }) => {
      const w = this.find(token);
      return { token, w, v: this.answerFor(w, answer) };
    });
    if (new Set(all.map((x) => x.w)).size !== all.length)
      throw refuse("A token appears twice in one delivery");
    const { sched } = this.run;
    const at = (w) => (sched === null ? undefined : sched.host.find((x) => x.id === w.id));
    const decided = all.map((x) => at(x.w));
    const delivered = [];
    all.forEach(({ token, w, v }, i) => {
      const own = decided[i];
      if (
        own !== undefined &&
        decided.some((o) => o !== undefined && o.decision === own.decision && o.branch < own.branch)
      )
        return;
      inRun(this.run, () => answerRequest(w.id, v));
      this.drop(w);
      delivered.push(token);
    });
    this.syncWithdrawn();
    this.syncEvents();
    return delivered;
  }
  /**
   * Start to cancel at a request: `unwinding`, or `deferred` when an acquire or a release waits for it. `failed`: the
   * request won't be answered, so an acquire ends there.
   */
  cancel(token, failed = false) {
    const w = this.find(token);
    const unwinding = inRun(this.run, () => cancelRequest(w.id, failed));
    this.syncEvents();
    if (!unwinding) return "deferred";
    this.drop(w);
    this.cancelled.add(w.index);
    return "unwinding";
  }
  /** End the run without cleanup. False: it had ended. */
  abandon() {
    if (this.ended) return false;
    this.finish();
    this.events = [];
    return true;
  }
}

function answerRequest(id, v) {
  if (M.sched === null) return answer(v);
  //#if new Sched
  const s = M.sched;
  const w = s.host.find((x) => x.id === id);
  if (w === undefined) return;
  // The other alternatives of the decision stop waiting now.
  for (const x of s.host) if (x.decision === w.decision && x !== w) s.withdrawn.push(x.id);
  s.host = s.host.filter((x) => x.decision !== w.decision);
  s.inbox.push({ decision: w.decision, branch: w.branch, value: v });
  //#end
}
/**
 * Cancel the run at request `id`. False: the request stays, for an acquire, a release or an actor that may still serve
 * one. `failed`: the host won't answer it, so an acquire that needs the answer ends here.
 */
function cancelRequest(id, failed) {
  if (M.sched === null) {
    if (failed ? within(M.k, RELEASE) : masks(M.k)) {
      M.cancel_requested = true;
      return false;
    }
    if (M.trace !== null) traceUnasked(TO_CANCELLED);
    M.pending = null;
    transfer(TR_CANCEL, $U, 0);
    return true;
  }
  //#if new Sched
  const w = M.sched.host.find((x) => x.id === id);
  if (w === undefined) return false;
  const { task } = w.decision;
  const ends = failed && giveUp(task);
  M.sched.inbox.push({ decision: null });
  if (ends) return true;
  if (masks(task.fiber.k)) return false;
  for (let { scope } = task; scope !== null; { scope } = scope.owner)
    if (scope.actor || (scope.masked && masks(scope.owner.fiber.k))) return false;
  //#end
  return true;
}
/**
 * `asker` won't get the answer it waits for. Stop it now, also in an acquire. If it runs a call for an actor, that is
 * the caller, and the actor goes on. A release keeps waiting. True: `asker` itself stops. False also where no acquire
 * needs the answer, so that an ordinary cancellation is enough.
 */
function giveUp(asker) {
  let stops = asker;
  let t = asker;
  let acquires = false;
  for (;;) {
    const top = stackOf(t);
    if (within(top, RELEASE)) return false;
    if (within(top, ACQUIRE)) acquires = true;
    const call = findFrame(top, ACTOR_REPLY);
    if (call !== null) {
      if (call.to === null || !pending(call.to)) return false;
      t = call.to.task;
      stops = t;
    } else if (t.scope === null) break;
    else {
      const { scope } = t;
      t = scope.owner;
      // It waits for an actor to start.
      const { k } = t.fiber;
      if (t.state === TS_PARKED && k.kind === ACTOR && k.scope === scope) stops = t;
    }
  }
  if (!acquires) return false;
  M.sched.inbox.push({ decision: null, task: stops });
  return stops === asker;
}
/** End the run with the defect `d` for request `id`, which the host does not serve. */
function refuseRequest(id, d) {
  M.defects.push(d);
  //#if new Sched
  if (M.sched !== null) {
    const w = M.sched.host.find((x) => x.id === id);
    if (w !== undefined) giveUp(w.decision.task);
    M.sched.host = M.sched.host.filter((x) => x.id !== id);
    return failTasks(M.defects.length - 1);
  }
  //#end
  if (M.trace !== null) traceUnasked(TO_DEFECT, d.code);
  M.pending = null;
  transfer(TR_DEFECT, $U, M.defects.length - 1);
}

/**
 * The program as the host sees it. `request` answers the operations of docs/wasm-protocol.md, with objects for
 * messages and the host's own values in them; the rest is a shorter way to say the same.
 */
class Program {
  #live = new Map();
  #last = 0;

  /** Whether a step can be given a budget. */
  get metered() {
    return P.metered;
  }
  /** The effects a host may provide. */
  get effects() {
    return P.effects;
  }
  /** The functions a host may call. */
  get functions() {
    return Object.keys(P.entries).sort(textOrder);
  }
  /** SHA-256 of the program's artifact, in hex: what a journal of its runs is tied to. */
  get artifact() {
    return P.artifact;
  }
  /** Use the host's own classes for values: `{ UNIT, Tuple, Variant, RecordValue, RangeValue, Opaque }`. */
  use(classes) {
    H = classes;
    return this;
  }
  /** What entry `name` takes and needs. */
  signature(name) {
    const e = entryNamed(name);
    return { params: e.params.map((x) => x[0]), requirements: e.needs };
  }
  /** Call an entry that needs nothing of the host. */
  call(name, ...args) {
    if (entryNamed(name).needs.length > 0)
      throw refuse(`${name} requires host capabilities; use start() or run() to execute it`);
    const run = begin(name, args, {}, undefined);
    const live = new Live(0, run, [], []);
    const s = live.step();
    if (s.status === "done") return s.value;
    throw refuse(
      s.status === "suspended"
        ? `The execution waits on ${s.request.effect}.${s.request.op}; resume or cancel it`
        : "The execution was cancelled",
    );
  }
  /** Prepare a run of an entry: its number. */
  start(name, args = [], { capabilities = [], limits = {}, trace } = {}) {
    const run = begin(name, args, limits, trace);
    for (const c of capabilities)
      if (!P.effects.includes(c))
        throw refuse(`Capability ${c} is not an effect declared by the script`);
    const missing = P.entries[name].needs.filter((x) => !capabilities.includes(x));
    if (missing.length > 0)
      throw refuse(`${name} requires ${missing.join(", ")}, which the host does not provide`);
    const live = new Live(++this.#last, run, capabilities, P.entries[name].instances ?? []);
    this.#live.set(live.id, live);
    return live.id;
  }
  /** Execution number `id`. */
  execution(id) {
    const live = this.#live.get(id);
    if (live === undefined)
      throw failure(
        "host",
        "unknown-handle",
        `No execution ${id}; it was disposed or never started`,
        -1,
      );
    return live;
  }

  request(op, r) {
    const live = () => this.execution(r.execution);
    switch (op) {
      case "signature":
        return this.signature(r.entry);
      case "call":
        return { value: this.call(r.entry, ...r.args) };
      case "start":
        return { execution: this.start(r.entry, r.args, r) };
      case "step": {
        const x = live();
        try {
          const s = x.step(r.budget === undefined ? undefined : Number(r.budget));
          return { ...s, ...x.news() };
        } catch (e) {
          if (e instanceof TelosFailure) Object.assign(e.failure, x.news());
          throw e;
        }
      }
      case "pending": {
        const x = live();
        return {
          suspension:
            x.waiting.length === 0 ? null : { status: "suspended", ...x.shown(x.waiting[0]) },
        };
      }
      case "outstanding": {
        const x = live();
        return { requests: x.waiting.map((w) => x.shown(w)) };
      }
      case "complete": {
        const x = live();
        x.complete(r.token, r.answer);
        return x.news();
      }
      case "complete_together": {
        const x = live();
        return { delivered: x.completeTogether(r.answers), ...x.news() };
      }
      case "cancel": {
        const x = live();
        return { cancel: x.cancel(r.token, r.failed === true), ...x.news() };
      }
      case "abandon":
        return { abandoned: live().abandon() };
      case "drop_program":
        return { dropped: true };
      case "drop_execution": {
        const x = this.#live.get(r.execution);
        this.#live.delete(r.execution);
        return { dropped: x !== undefined, abandoned: x !== undefined && x.abandon() };
      }
      case "stats":
        return { programs: 1, executions: this.#live.size, graphs: 0 };
    }
    throw failure("host", "malformed-request", `Unknown operation ${quote(op)}`, -1);
  }

  /**
   * Run an entry to its end, answering each request with `handlers[Effect][Op](...args)`, which may be async. A handler
   * that throws cancels the run, whose cleanup goes on with the same handlers, and is what `run` throws. Handlers that
   * still run keep their request if the run needs it: an acquire that began is finished, and released.
   */
  async run(name, args = [], handlers = {}) {
    const id = this.start(name, args, { capabilities: Object.keys(handlers) });
    const x = this.execution(id);
    const asked = new Map();
    let thrown = null;
    let settled = [];
    let wake = null;
    const ask = ({ token, request: { effect, op, args: given } }) => {
      asked.set(token, true);
      const arrive = (s) => {
        settled.push(s);
        wake?.();
      };
      Promise.resolve()
        .then(() => {
          const table = handlers[effect];
          const f = table?.[op];
          // The `toString` that every object has answers nothing.
          if (typeof f !== "function" || f === Object.prototype[op])
            throw refuse(`Host provides ${effect} but has no function for ${effect}.${op}`);
          return f.apply(table, given);
        })
        .then(
          (v) => arrive({ token, v }),
          (error) => arrive({ token, error, failed: true }),
        );
    };
    /** Cancel the run at requests that won't have an answer. */
    const stop = (failed) => {
      for (const y of failed) {
        // Nothing else can end a release, so a second failure gives up on the cleanup. An acquire just ends.
        if (x.cancel(y.token, true) === "deferred" && thrown !== null) throw thrown.error;
        thrown ??= y;
      }
    };
    /** Deliver answers together; those that don't fit are returned. */
    const deliver = (answers) => {
      const give = (some) => x.completeTogether(some.map((y) => ({ token: y.token, answer: y.v })));
      try {
        if (answers.length > 0) give(answers);
        return [];
      } catch (error) {
        if (answers.length === 1) return [{ token: answers[0].token, error }];
        return answers.flatMap((y) => deliver([y]));
      }
    };
    try {
      for (;;) {
        const s = x.step();
        if (s.status === "done") return s.value;
        if (s.status === "cancelled")
          throw thrown === null ? refuse("The run was cancelled") : thrown.error;
        for (const w of x.news().withdrawn ?? []) asked.delete(w.token);
        for (const w of x.waiting) if (!asked.has(`${id}:${w.index}`)) ask(x.shown(w));
        if (settled.length === 0) await new Promise((resolve) => (wake = resolve));
        wake = null;
        const batch = settled.filter((y) => asked.delete(y.token));
        settled = [];
        stop(batch.filter((y) => y.failed));
        // Whoever was cancelled just now drops its answer.
        stop(deliver(batch.filter((y) => !y.failed)));
      }
    } catch (error) {
      throw thrown === null ? error : thrown.error;
    } finally {
      this.request("drop_execution", { execution: id });
    }
  }
}
