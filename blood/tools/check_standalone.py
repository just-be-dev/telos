#!/usr/bin/env python3
"""Checks `telos compile --standalone` on whole files.

    blood build telos.standalone.main -o out/telos-standalone && blood build telos.main -o out/telos
    python3 -I tools/check_standalone.py [--rust ../target/release/telos]

- examples/cli/calc.telos and an echo program run from one file, copied alone into an empty root with
  only the C library where `unshare` allows that, and with --rust their output is what `telos run` returns.
- A file whose program is cut, changed or of another version is refused before anything runs.
"""
import argparse, concurrent.futures, json, os, random, re, shutil, struct, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CALC = os.path.join(os.path.dirname(HERE), "examples", "cli", "calc.telos")
ECHO = """import std/iterate
import std/string
fn main(argv: List<String>) -> { code: Int, stdout: String, stderr: String } {
    { code: iterate.count(argv), stdout: string.join(argv, "|"), stderr: "é\\n" }
}
"""
failures = 0


def expect(what, got, want):
    global failures
    if got != want:
        failures += 1
        print(f"FAIL {what}\n  got  {got!r}\n  want {want!r}")


def run(cmd, **more):
    p = subprocess.run(cmd, capture_output=True, **more)
    return p.returncode, p.stdout, p.stderr


def fnv(data):
    h = 0xCBF29CE484222325
    for b in data:
        h = (h ^ b) * 0x100000001B3 & 0xFFFFFFFFFFFFFFFF
    return h


def alone(exe, folder):
    """A root that holds the file and the C library, and a command that runs in it."""
    root = os.path.join(folder, "root")
    os.makedirs(os.path.join(root, "proc"))
    listed = run(["ldd", exe], env={})[1].decode()
    for lib in re.findall(r"(/\S+)", listed):
        os.makedirs(root + os.path.dirname(lib), exist_ok=True)
        shutil.copy(lib, root + lib)
    shutil.copy(exe, os.path.join(root, "app"))
    inside = 'mount -t proc proc "$0/proc" && exec env -i "$(command -v chroot)" "$0" /app "$@"'
    return ["unshare", "--mount", "--pid", "--fork", "sh", "-c", inside, root]


def literal(args):
    text = json.dumps(args, ensure_ascii=False)
    return re.sub(r"\{", r"\\{", text)


def arguments(rng):
    words = ["sum", "range", "pow", "-v", "--verbose", "--step", "-s", "--separator", "--help", "--version", "--", "1", "2", "-3", "10", "64", "0", "x", "", "a b", "é", "--step=0", ","]
    first = rng.choice(["sum", "range", "pow", None])
    return ([first] if first else []) + [rng.choice(words) for _ in range(rng.randrange(6))]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--rust", help="a build of the Rust telos to compare with")
    p.add_argument("--seed", type=int, default=1)
    o = p.parse_args()
    rng = random.Random(o.seed)
    telos, runtime = os.path.join(HERE, "out", "telos"), os.path.join(HERE, "out", "telos-standalone")
    with tempfile.TemporaryDirectory() as folder:
        calc, echo, source = (os.path.join(folder, n) for n in ("calc", "echo", "echo.telos"))
        with open(source, "w") as f:
            f.write(ECHO)
        expect("compile calc", run([telos, "compile", "--standalone", "-o", calc, CALC]), (0, b"", b""))
        expect("compile echo beside its source", run([telos, "compile", "--standalone", source]), (0, b"", b""))

        expect("calc", run([calc, "sum", "1", "2", "3"]), (0, b"6\n", b""))
        expect("calc by name", run(["calc", "pow", "2", "64"], env={"PATH": folder}), (0, b"18446744073709551616\n", b""))
        expect("echo", run([echo, "a b", "", "ü"]), (3, "a b||ü".encode(), "é\n".encode()))
        expect("argument", run([echo, "a", b"\xff"]), (64, b"", b"echo: argument 2 is not valid UTF-8\n"))
        expect("exit code", run([echo] + ["x"] * 256)[::2], (70, b"echo: main returned the exit code 256, which is outside 0..255\n"))
        expect("closed pipe", run(["sh", "-c", f'{{ "{calc}" range 1 60000; echo $? >&2; }} | true']), (0, b"", b"141\n"))
        jailed = alone(calc, folder)
        if run(jailed[:4] + ["true"])[0] == 0:
            expect("calc alone in an empty root", run(jailed + ["sum", "1", "2", "3"]), (0, b"6\n", b""))
        else:
            print("skipped: calc alone in an empty root (unshare is not allowed here)")

        whole = open(calc, "rb").read()
        base = os.path.getsize(runtime)
        victim = os.path.join(folder, "victim")

        def refused(what, data, why=None):
            with open(victim, "wb") as f:
                f.write(data)
            os.chmod(victim, 0o755)
            status, out, err = run([victim, "sum", "1"])
            expect(what, (status, out), (70, b""))
            if why:
                expect(what, err.decode(), f"victim: {why}\n")

        none = "there is no program in this file, or its end is missing"
        damaged = "this file is damaged: "
        refused("the runtime alone", whole[:base], none)
        refused("something after the end", whole + b"\n", none)
        refused("another length", whole[:-16] + struct.pack("<Q", 1 << 63) + whole[-8:], damaged + "its program is longer than the file")
        refused("a flipped bit", whole[: base + 100] + bytes([whole[base + 100] ^ 1]) + whole[base + 101 :], damaged + "the artifact's checksum does not match: it is damaged")
        header = bytearray(whole[base : base + 24])
        header[8] = 9
        refused("another version", whole[:base] + bytes(header) + whole[base + 24 :], damaged + "artifact format version 9 is not supported (this runtime reads version 4); recompile it from source")
        payload = whole[base + 24 : -16]
        expect("the checksum of this script", struct.pack("<Q", fnv(payload)), whole[base + 16 : base + 24])
        for i in range(400):
            at = rng.randrange(base, len(whole)) if i >= 40 else base + (i if i < 24 else len(whole) - base - 40 + i)
            refused(f"byte {at} changed", whole[:at] + bytes([whole[at] ^ rng.randrange(1, 256)]) + whole[at + 1 :])
            cut = rng.randrange(base, len(whole))
            refused(f"cut at {cut}", whole[:cut], none)
        # The checksum made right again, so that the damage reaches the decoder: refused, or a program all the same.
        for i in range(80):
            at = rng.randrange(len(payload))
            changed = payload[:at] + bytes([payload[at] ^ rng.randrange(1, 256)]) + payload[at + 1 :]
            with open(victim, "wb") as f:
                f.write(whole[: base + 16] + struct.pack("<Q", fnv(changed)) + changed + whole[-16:])
            os.chmod(victim, 0o755)
            status = run([victim, "sum", "1", "2"], timeout=60)[0]
            if status < 0:
                expect(f"resealed byte {at}", status, "no signal")

        if o.rust:
            shown = re.compile(r'^\{ ?code: (-?\d+), stderr: (".*"), stdout: (".*") ?\}\n$', re.S)
            artifact = os.path.join(folder, "calc.telosc")
            expect("telos compile", run([o.rust, "compile", "-o", artifact, CALC]), (0, b"", b""))
            text = lambda s: json.loads(s.replace("\\{", "{").replace("\\}", "}")).encode()

            def compare(args):
                r = run([o.rust, "run", artifact, literal(args)])
                m = shown.match(r[1].decode())
                if not m:
                    return expect(f"telos run {args}", r, "an Output")
                expect(f"calc {args}", run([calc] + args), (int(m[1]), text(m[3]), text(m[2])))

            with concurrent.futures.ThreadPoolExecutor() as pool:
                list(pool.map(compare, [arguments(rng) for _ in range(300)]))
    print("failed" if failures else "ok", failures or "")
    return 1 if failures else 0


sys.exit(main())
