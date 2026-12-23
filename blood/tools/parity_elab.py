#!/usr/bin/env python3
"""Compare the completions and full-row evidence of both checkers, program by program.

    (cd tools/reference/elab-ref && cargo build --release --offline -j2)
    blood build telos.elab.main -o out/elab
    python3 tools/parity_elab.py FILE...
"""
import os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.path.join(HERE, "reference/elab-ref/target/release/elab-ref")
PORT = os.path.join(HERE, "../out/elab")


def programs(binary, files):
    out = subprocess.run([binary, *files], capture_output=True, text=True).stdout
    parts = (p.partition("\n") for p in ("\n" + out).split("\n== ")[1:])
    return {name: rest for name, _, rest in parts}


def main():
    same = unported = lines = 0
    wrong = []
    files = sys.argv[1:]
    for i in range(0, len(files), 200):
        want, got = programs(REF, files[i:i + 200]), programs(PORT, files[i:i + 200])
        for f in files[i:i + 200]:
            a, b = want.get(f), got.get(f)
            if b is not None and b.strip() == "unported":
                unported += 1
            elif a is not None and b is not None and a.strip() == b.strip():
                same += 1
                lines += len(a.splitlines())
            else:
                wrong.append(f)
    print(f"files {len(files)}: identical {same} ({lines} decisions), unported {unported}, wrong {len(wrong)}")
    for f in wrong[:20]:
        print("  wrong", f)
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
