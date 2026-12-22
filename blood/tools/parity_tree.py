"""Parity with Rust of what the `dump` format leaves out: whole trees, layout and the libraries.

    python3 -I tools/parity_tree.py [--mutants N] [--seed N] [--keep DIR] [--show N]

Builds two programs in a temporary directory: full_tree/main.rs against the Rust crates, and
full_tree/main.blood.txt (which does not check without that) against a copy of this package whose tree types also derive `Show`. For every
source both answer: the whole module (every span, visibility, import, type parameter, requirement
binding) with spans from base 7, the outcome at max_depth 4, every layout token and role, the tree
after `link` and `link_iterate`, and `preserves(previous source, this source)`.

Rust `Debug` and Blood `Show` write trees differently, so both are reduced to the same sequence of
field names, variant names and values. That drops what differs in form only: braces, parentheses, commas
and spaces (also inside strings), enum prefixes and `Box(..)`.
"""
import argparse, importlib.util, json, os, random, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("parity_syntax", os.path.join(HERE, "parity_syntax.py"))
syntax = importlib.util.module_from_spec(spec)
spec.loader.exec_module(syntax)

RUST_STRING = re.compile(r'"((?:\\.|[^"\\])*)"')
ESCAPE = re.compile(r"\\(?:u\{([0-9a-f]+)\}|(.))")
SIMPLE = {"n": "\\n", "t": "\t", "r": "\r", "0": "\0"}


def rust_text(m):
    return ESCAPE.sub(lambda e: chr(int(e.group(1), 16)) if e.group(1) else SIMPLE.get(e.group(2), e.group(2)), m.group(1))


def json_text(m):
    return json.loads(m.group(0)).replace("\n", "\\n")


FORM = re.compile(r"\b[A-Z]\w*\.(?=[A-Z])|\{ (?:0|value): |(?<=,) [1-9]: |\bBox(?=\()")
NOISE = re.compile(r"[(){} ,]")


def reduce(line, rust):
    kind, _, text = line.partition("\t")
    if kind == "linked" or kind == "module" or kind in ("wait", "file", "iterate", "shallow"):
        if text.startswith("refused "):
            text = RUST_STRING.sub(rust_text if rust else json_text, text)
            text = re.sub(r"\b(?:start|end): ", "", text).replace("refused Syntax", "refused syntax")
        elif rust:
            text = RUST_STRING.sub(rust_text, text)
            text = text.replace("requires: ", "reqs: ").replace("hidden: {}", "hidden: []")
        else:
            text = text.replace("requires: ", "reqs: ")
        text = NOISE.sub("", FORM.sub("{", text))
        return kind + "\t" + text.replace("start:", "").replace("end:", "")
    if kind == "layout":
        return kind + "\t" + NOISE.sub("", RUST_STRING.sub(rust_text if rust else json_text, re.sub(r"\b(?:start|end): ", "", text)).replace("refused Syntax", "refused syntax"))
    return line


def respaced(rng, text):
    """The source with edits a formatter could make, right or wrong, for `preserves`."""
    toks = syntax.TOKEN.findall(text)
    for _ in range(rng.choice((0, 1, 1, 2, 3))):
        if not toks:
            break
        i = rng.randrange(len(toks))
        kind = rng.randrange(7)
        spaces = [k for k, t in enumerate(toks) if t.isspace()]
        if kind == 0 and spaces:
            toks[rng.choice(spaces)] = rng.choice((" ", "\n", "  ", "\n    ", "\t", ""))
        elif kind == 1:
            toks.insert(i, rng.choice((" ", "\n", "  ")))
        elif kind == 2:
            opens = [k for k, t in enumerate(toks) if t == "=" and k + 2 < len(toks)]
            if opens:
                toks.insert(rng.choice(opens) + 1, " |")
        elif kind == 3:
            bars = [k for k, t in enumerate(toks) if t == "|"]
            if bars:
                del toks[rng.choice(bars)]
        elif kind == 4:
            joined = "".join(toks)
            toks = syntax.TOKEN.findall(rng.choice((joined.replace("() {", " {"), joined.replace("()", "( )"), re.sub(r"(\w) \{", r"\1() {", joined))))
        elif kind == 5:
            toks.append(rng.choice(("// c\n", "\n", " ")))
        else:
            toks[i] = rng.choice(syntax.PIECES)
    return "".join(toks)


def build(tmp):
    rust, blood = os.path.join(tmp, "rust"), os.path.join(tmp, "blood")
    os.makedirs(os.path.join(rust, "src"), exist_ok=True)
    shutil.copy(os.path.join(HERE, "full_tree/main.rs"), os.path.join(rust, "src/main.rs"))
    crates = os.path.join(syntax.REPO, "crates")
    with open(os.path.join(rust, "Cargo.toml"), "w") as f:
        f.write(f'[package]\nname = "full-tree"\nversion = "0.0.0"\nedition = "2024"\n[workspace]\n[dependencies]\n'
                f'telos-core = {{ path = "{crates}/telos-core" }}\ntelos-syntax = {{ path = "{crates}/telos-syntax" }}\n')
    subprocess.run(["cargo", "build", "--release", "--offline", "-q"], cwd=rust, check=True)
    package = os.path.dirname(HERE)
    for part in ("core", "ir", "syntax"):
        shutil.rmtree(os.path.join(blood, part), ignore_errors=True)
        shutil.copytree(os.path.join(package, part), os.path.join(blood, part))
    shutil.copy(os.path.join(package, "package.blood"), blood)
    shutil.copy(os.path.join(HERE, "full_tree/main.blood.txt"), os.path.join(blood, "main.blood"))
    for part in ("core/source.blood", "ir/ast.blood", "ir/int.blood"):
        path = os.path.join(blood, part)
        text = syntax.read(path)
        with open(path, "w") as f:
            f.write(re.sub(r"@derive\(([^)]*)\)", r"@derive(\1, Show)", text))
    subprocess.run(["blood", "build", "telos.fulltree.main", "-o", os.path.join(tmp, "full")], cwd=blood, check=True, stdout=subprocess.DEVNULL)
    return os.path.join(rust, "target/release/full-tree"), os.path.join(tmp, "full")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mutants", type=int, default=5000)
    ap.add_argument("--seed", type=int, default=20261222)
    ap.add_argument("--keep", help="build here and keep it")
    ap.add_argument("--show", type=int, default=5)
    args = ap.parse_args()
    tmp = args.keep or tempfile.mkdtemp()
    binaries = build(os.path.abspath(tmp))
    rng = random.Random(args.seed)
    bad = 0
    for name, sources in syntax.build_groups(args.mutants, args.seed).items():
        sources = [s.replace("\0", "") for s in sources]
        pairs = [t for s in sources for t in (s, respaced(rng, s))]
        counts = {"module": [0, 0, 0], "shallow": [0, 0, 0], "layout": [0, 0, 0], "linked": [0, 0, 0], "preserves": [0, 0, 0]}
        fixed_bad = 0
        for k in range(0, len(pairs), 2000):
            part = pairs[k : k + 2000]
            data = "\0".join(part).encode()
            out = [subprocess.run([b], input=data, capture_output=True, check=True, timeout=600).stdout.decode().split("\n") for b in binaries]
            if len(out[0]) != len(out[1]):
                print("line counts differ", len(out[0]), len(out[1]))
                bad += 1
            for n, (x, y) in enumerate(zip(*out)):
                if not x:
                    continue
                a, b = reduce(x, True), reduce(y, False)
                kind = x.partition("\t")[0]
                if kind in counts:
                    counts[kind][0] += 1
                    counts[kind][1] += "\trefused" not in a and a != "linked\t-" and a != "preserves\tfalse"
                    counts[kind][2] += a != b
                else:
                    fixed_bad += a != b
                if a != b:
                    bad += 1
                    if args.show > 0:
                        args.show -= 1
                        i = next((i for i in range(min(len(a), len(b))) if a[i] != b[i]), min(len(a), len(b)))
                        src = part[(n - 3) // 5][:200] if n >= 3 else ""
                        print(f"  --- {kind} of {src!r}\n   rust  {a[max(0, i - 80) : i + 120]!r}\n   blood {b[max(0, i - 80) : i + 120]!r}")
        shown = ", ".join(f"{k} {v[0]} ({v[1]} positive, {v[2]} differ)" for k, v in counts.items())
        print(f"{name}: {shown}; fixed texts differ: {fixed_bad}")
    print("mismatches:", bad)
    if not args.keep:
        shutil.rmtree(tmp)
    sys.exit(bad != 0)


if __name__ == "__main__":
    main()
