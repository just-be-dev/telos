#!/usr/bin/env python3
"""The cache of checked programs (cli/cache.blood) with whole commands on real files: a command says the same without the
cache, when it fills it and when it is answered from it, and whatever is wrong with the cache goes unnoticed.

    blood build telos.main -o out/telos && python3 -I tools/test_cache.py [--bin out/telos] [--files 'GLOB'...]
"""
import argparse
import concurrent.futures
import glob
import os
import shutil
import subprocess
import sys
import tempfile
import time

options = argparse.ArgumentParser()
options.add_argument("--bin", default="out/telos")
options.add_argument("--files", nargs="*", default=[], help="compare check, compile and test over these programs too")
options = options.parse_args()
binary = os.path.abspath(options.bin)
top = os.path.realpath(tempfile.mkdtemp())
work = os.path.join(top, "work")
cache = os.path.join(top, "cache", "telos")
os.makedirs(work)
clean = {k: v for k, v in os.environ.items() if not k.startswith(("TELOS_", "XDG_"))}
failures = []
count = 0


def expect(name, good, detail=""):
    global count
    count += 1
    if not good:
        failures.append(name)
        print(f"FAIL {name} {detail}"[:2000])


def write(path, text):
    path = os.path.join(work, path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(text if isinstance(text, bytes) else text.encode())


def telos(args, stdin="", env=None, where=None, command=None):
    p = subprocess.run((command or [binary]) + args, input=stdin.encode(), capture_output=True, cwd=where or work,
                       env={**clean, "HOME": top, "TELOS_CACHE": cache, **(env or {})})
    return p.returncode, p.stdout, p.stderr


def entries():
    """The files of the cache. An entry that is written again is another file."""
    if not os.path.isdir(cache):
        return {}
    return {e.name: e.inode() for e in os.scandir(cache)}


def forget():
    shutil.rmtree(cache, ignore_errors=True)


def out_of(args):
    """What `compile` wrote, taken away."""
    if "--out" not in args:
        return None
    path = os.path.join(work, args[args.index("--out") + 1])
    if not os.path.exists(path):
        return None
    with open(path, "rb") as f:
        found = f.read()
    os.remove(path)
    return found


def same(name, args, stdin="", kept=True, where=None):
    """Without the cache, filling it, and from it. With `kept`, the last must have been answered from it."""
    forget()
    plain = telos([args[0], "--no-cache"] + args[1:], stdin, where=where), out_of(args)
    expect(f"{name}: --no-cache keeps nothing", not os.path.exists(cache))
    first = telos(args, stdin, where=where), out_of(args)
    before = entries()
    second = telos(args, stdin, where=where), out_of(args)
    expect(f"{name}: filling the cache", first == plain, f"{first} {plain}")
    expect(f"{name}: from the cache", second == plain, f"{second} {plain}")
    expect(f"{name}: {'kept' if kept else 'not kept'}", len(before) == (1 if kept else 0) and entries() == before, f"{before} {entries()}")
    return plain


def answered(name, args, wanted, hit=None):
    """`args` give what they give without the cache; with `hit`, whether they were answered from it."""
    before = entries()
    got = telos(args)
    expect(name, got == telos([args[0], "--no-cache"] + args[1:]) and (wanted is None or got[1].decode() == wanted), str(got))
    if hit is not None:
        expect(f"{name}: {'answered' if hit else 'checked'}", (entries() == before) == hit)


# --- what each command prints ---------------------------------------------------------------------------------------------

write("lib/a.telos", """effect Ask = | Name(n: Int) -> Int
pub fn f() -> Int { 1 }
pub fn bad(n: Int) -> Int { 10 / n }
""")
write("main.telos", """import lib/a {f, bad}
import std/list
effect Log = | Ev(label: String) -> Int
error Lost(key: String)
fn main() -> Int { f() }
fn long() -> Int { list.length([1, 2]) }
fn defect(n: Int) -> Int { bad(n) }
fn index() -> Int { [1, 2][7] }
fn asks() -> Int requires Log { Log.Ev("a") + 1 }
fn lost(k: String) -> Result<Int, Lost> { Err(Lost(k)) }
""")
write("warns.telos", """effect Ask = | Get(n: Int) -> Int
impl X for Ask {
    Get(1) => 2
}
fn main() -> Int { 1 }
""")
write("rejected.telos", "import lib/a {f}\nfn main() -> String { f() }\n")
write("syntax.telos", "fn main( {\n")
write("missing.telos", "import lib/none {f}\nfn main() -> Int { f() }\n")
write("bytes.telos", b"fn main() { \"\xff\" }\n")
write("whole.telos", "import std\nfn main() { std.list.length([1, 2]) }\n")
write("std.telos", "import std\nfn main() { std.list.length([1, 2, 3]) }\n")
write("app.telos", """import std/cli {Output}
fn main(args: List<String>) -> Output { { code: 3, stdout: "out", stderr: "err" } }
""")
write("t/sums.telos", """import std/test {Suite, expect_equal, suite, test}
import near
pub fn tests() -> List<Suite> {
    [suite("sums", [test("good") { expect_equal(near.one(), 1) }, test("bad") { expect_equal(near.one(), 2) }, test("defect") { expect_equal(near.zero() / near.zero(), 1) }])]
}
""")
write("t/near.telos", "pub fn one() -> Int { 1 }\npub fn zero() -> Int { 0 }\n")

same("check", ["check", "main.telos"])
same("types", ["check", "--types", "main.telos"])
warned = same("warnings of check", ["check", "warns.telos"])
expect("there are warnings", b"warning[" in warned[0][1], str(warned))
warned = same("warnings of run", ["run", "warns.telos"])
expect("run warns too", b"warning[" in warned[0][2] and warned[0][1] == b"1\n", str(warned))
same("run", ["run", "main.telos"])
same("another entry", ["run", "--entry", "long", "main.telos"])
defect = same("a defect in an import", ["run", "--entry", "defect", "main.telos", "0"])
expect("it has a place", b"lib/a.telos:3:" in defect[0][2], str(defect))
same("a defect in the entry", ["run", "--entry", "index", "main.telos"])
same("no such entry", ["run", "--entry", "nope", "main.telos"])
same("an argument that does not fit", ["run", "--entry", "defect", "main.telos", '"x"'])
same("an error value", ["run", "--entry", "lost", "main.telos", '"x"'])
same("a grant that is missing", ["run", "--entry", "asks", "main.telos"])
same("an answer, after a refused one", ["run", "--entry", "asks", "--grant", "Log", "main.telos"], '"x"\n(\n41\n')
same("the end of input", ["run", "--entry", "asks", "--grant", "Log", "main.telos"], "")
same("standard input", ["run", "-"], "import lib/a {f}\nfn main() -> Int { f() }\n")
same("check of standard input", ["check", "-"], "import lib/a {f}\nfn main() -> Int { f() }\n")
same("the library in one import", ["run", "whole.telos"])
same("a program with the name of the library", ["run", "std.telos"], kept=False)
same("compile", ["compile", "--out", "o.telosc", "main.telos"])
same("compile with warnings", ["compile", "--out", "o.telosc", "warns.telos"])
same("compile to standard output", ["compile", "-o", "-", "main.telos"])
same("compile of standard input", ["compile", "--out", "o.telosc", "-"], "fn main() { 1 }\n")
same("test", ["test", "t"])
same("test of some cases", ["test", "-k", "good", "t"])
for name in ["rejected", "syntax", "missing", "bytes", "absent"]:
    for command in [["check"], ["check", "--types"], ["run"], ["compile", "--out", "o.telosc"]]:
        same(f"{' '.join(command)} {name}", command + [f"{name}.telos"], kept=False)
if os.path.exists(os.path.join(os.path.dirname(binary), "telos-standalone")):
    same("a standalone program", ["compile", "--standalone", "--out", "o", "app.telos"])
    same("one that cannot stand alone", ["compile", "--standalone", "--out", "o", "main.telos"], kept=False)

forget()
telos(["run", "main.telos"])
answered("compile uses what run kept", ["compile", "-o", "-", "main.telos"], None, hit=True)
answered("so does another entry", ["run", "--entry", "long", "main.telos"], "2\n", hit=True)
answered("check has its own", ["check", "main.telos"], "main.telos: verified\n", hit=False)
answered("--types has its own", ["check", "--types", "main.telos"], None, hit=False)
answered("two files, one of them kept", ["check", "warns.telos", "main.telos"], None, hit=False)
answered("another spelling of the file", ["check", "./main.telos"], "./main.telos: verified\n", hit=False)

# --- what changes ---------------------------------------------------------------------------------------------------------

F = "pub fn f() -> Int { %s }\n"
forget()
write("p/main.telos", "import lib/b {f}\nfn main() -> Int { f() }\n")
write("p/lib/b.telos", F % 1)
RUN = ["run", "p/main.telos"]
answered("first", RUN, "1\n", hit=False)
answered("again", RUN, "1\n", hit=True)
write("p/lib/b.telos", F % 2)
answered("an import that changed", RUN, "2\n", hit=False)
write("p/lib/b.telos", F % '"x"')
answered("an import that is refused now", RUN, "", hit=True)
write("p/lib/b.telos", "import c {g}\n" + F % "g()")
write("p/c.telos", "pub fn g() -> Int { 3 }\n")
answered("an import with an import", RUN, "3\n", hit=False)
write("p/c.telos", "pub fn g() -> Int { 4 }\n")
answered("the import of an import changed", RUN, "4\n", hit=False)
os.remove(os.path.join(work, "p/c.telos"))
answered("the import of an import is gone", RUN, "", hit=True)
os.mkdir(os.path.join(work, "p/c.telos"))
answered("a folder in its place", RUN, "", hit=True)
os.rmdir(os.path.join(work, "p/c.telos"))
write("p/c.telos", "pub fn g() -> Int { 4 }\n")
answered("back as it was", RUN, "4\n", hit=True)
write("other/c.telos", "pub fn g() -> Int { 4 }\n")
os.remove(os.path.join(work, "p/c.telos"))
os.symlink("../other/c.telos", os.path.join(work, "p/c.telos"))
answered("the same text, outside the root", RUN, "", hit=True)
os.remove(os.path.join(work, "p/c.telos"))
write("p/d.telos", "pub fn g() -> Int { 4 }\n")
os.symlink("d.telos", os.path.join(work, "p/c.telos"))
answered("a link to the same text within it", RUN, "4\n", hit=True)
write("p/main.telos", "import lib/b {f}\nfn main() -> Int { f() + 1 }\n")
answered("the entry changed", RUN, "5\n", hit=False)
if os.geteuid() != 0:
    os.chmod(os.path.join(work, "p/d.telos"), 0)
    answered("an import that cannot be read", RUN, "", hit=True)
    os.chmod(os.path.join(work, "p/d.telos"), 0o644)
shutil.copytree(os.path.join(work, "p"), os.path.join(work, "q"), symlinks=True)
write("q/lib/b.telos", F % 9)
expect("the same names and text in another folder", telos(["run", "main.telos"], where=os.path.join(work, "q"))[1] == b"10\n")
expect("and in the first", telos(["run", "main.telos"], where=os.path.join(work, "p"))[1] == b"5\n")

# --- what is wrong with the cache -----------------------------------------------------------------------------------------

forget()
RUN = ["run", "--entry", "long", "main.telos"]
good = telos(RUN)
[entry] = [os.path.join(cache, name) for name in entries()]
expect("private", os.stat(cache).st_mode & 0o777 == 0o700 and os.stat(entry).st_mode & 0o777 == 0o600)
with open(entry, "rb") as f:
    whole = f.read()
for name, content in ([(f"cut at {n}", whole[:n]) for n in [0, 1, 15, 16, 47, 48, 100, len(whole) // 2, len(whole) - 1]]
                      + [(f"byte {n}", whole[:n] + bytes([whole[n] ^ 1]) + whole[n + 1:]) for n in range(0, len(whole), len(whole) // 40)]
                      + [("longer", whole + b"x"), ("noise", os.urandom(5000))]):
    with open(entry, "wb") as f:
        f.write(content)
    expect(f"damaged, {name}", telos(RUN) == good)
    with open(entry, "rb") as f:
        expect(f"mended, {name}", f.read() == whole)
os.remove(entry)
os.mkdir(entry)
expect("a folder in the place of an entry", telos(RUN) == good and telos(RUN) == good)
expect("nothing is left behind", os.listdir(cache) == [os.path.basename(entry)])

forget()
os.makedirs(cache, 0o777)
os.chmod(cache, 0o777)
expect("a folder anyone may write to", telos(RUN) == good and entries() == {})
os.chmod(cache, 0o755)
expect("one that others may read", telos(RUN) == good and len(entries()) == 1)
forget()
write("file", "")
for name, place in [("a file", os.path.join(work, "file")), ("below a file", os.path.join(work, "file/x/telos")), ("no place", "/proc/none/telos"),
                    ("/dev/null", "/dev/null")]:
    expect(f"{name} in the place of the folder", telos(RUN, env={"TELOS_CACHE": place}) == good)
if os.geteuid() == 0:
    os.makedirs(cache, 0o700)
    os.chown(cache, 12345, 12345)
    expect("another user's folder", telos(RUN) == good and entries() == {})
    forget()
    os.mkdir(os.path.join(top, "home"))
    os.chown(os.path.join(top, "home"), 12345, 12345)
    expect("another user's home", telos(RUN, env={"TELOS_CACHE": "", "HOME": os.path.join(top, "home")}) == good and os.listdir(os.path.join(top, "home")) == [])
else:
    os.makedirs(cache, 0o500)
    expect("a folder that cannot be written", telos(RUN) == good and entries() == {})
    os.chmod(cache, 0o700)
os.makedirs(os.path.join(top, "real"), 0o700)
os.symlink(os.path.join(top, "real"), os.path.join(top, "link"))
expect("a link to a folder", telos(RUN, env={"TELOS_CACHE": os.path.join(top, "link")}) == good and len(os.listdir(os.path.join(top, "real"))) == 1)

at_home = os.path.join(top, "Library/Caches/telos" if sys.platform == "darwin" else ".cache/telos")
expect("in the home folder", telos(RUN, env={"TELOS_CACHE": ""}) == good and len(os.listdir(at_home)) == 1)
xdg = os.path.join(top, "xdg")
expect("in XDG_CACHE_HOME", telos(RUN, env={"TELOS_CACHE": "", "XDG_CACHE_HOME": xdg}) == good and len(os.listdir(os.path.join(xdg, "telos"))) == 1)
forget()
expect("no home", telos(RUN, env={"TELOS_CACHE": "", "HOME": ""}) == good)
expect("off", telos(RUN, env={"TELOS_CACHE": "off"}) == good and not os.path.exists(cache) and not os.path.exists(os.path.join(work, "off")))
telos(RUN, env={"TELOS_AS_RUST": "1"})
expect("not for the other form of the output", not os.path.exists(cache))

# --- other builds, and other processes ------------------------------------------------------------------------------------

forget()
telos(RUN)
copy = os.path.join(top, "telos")
shutil.copy2(binary, copy)
time.sleep(2.1)
expect("another build", telos(RUN, command=[copy]) == good and len(entries()) == 2)
expect("and again", telos(RUN, command=[copy]) == good and len(entries()) == 2)
expect("found by name", telos(RUN, command=["telos"], env={"PATH": f"/nowhere:{top}"}) == good and len(entries()) == 2)
os.utime(copy)
expect("too new to tell", telos(RUN, command=[copy]) == good and len(entries()) == 2)
if sys.platform == "linux":
    loader = next(iter(glob.glob("/lib64/ld-linux-*.so.*") + glob.glob("/lib/ld-linux-*.so.*")), None)
    if loader:
        forget()
        expect("run by the loader", telos(RUN, command=[loader, binary]) == good and not os.path.exists(cache))

forget()
with concurrent.futures.ThreadPoolExecutor(16) as pool:
    expect("many at once", all(r == good for r in pool.map(lambda _: telos(RUN), range(200))) and len(entries()) == 1)

# --- given programs -------------------------------------------------------------------------------------------------------

files = [f for pattern in options.files for f in glob.glob(pattern, recursive=True)]
forget()


def one(file):
    bad = []
    where, name = os.path.split(os.path.abspath(file))
    for args in [["check", "--types", name], ["check", name], ["compile", "-o", "-", name], ["test", name]]:
        plain = telos([args[0], "--no-cache"] + args[1:], where=where)
        for what in ["filling", "from"]:
            if telos(args, where=where) != plain:
                bad.append(f"{args} {file} {what} the cache")
    return bad


with concurrent.futures.ThreadPoolExecutor(4) as pool:
    for bad in pool.map(one, files):
        expect(str(bad), not bad)

shutil.rmtree(top)
print(f"{count - len(failures)} of {count} as expected" + (f", over {len(files)} given programs" if files else ""))
sys.exit(1 if failures else 0)
