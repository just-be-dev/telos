#!/usr/bin/env -S python3 -I
"""Artifact parity between the Blood port and the Rust reference.

Compiles every .telos program `telos compile` accepts, has the Blood binary decode and
re-encode each artifact (it must reproduce the bytes), then gives the same damaged artifacts
to both implementations and compares their verdict lines (category, offset and reason).

  blood build telos.artifact.main -o out/artifact
  tools/parity_artifact.py [--mutations N] [--seed S]
"""
import argparse
import os
import random
import struct
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
REPO = Path(__file__).resolve().parents[2]
HEADER = 24


def fnv1a(data):
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def seal(version, payload):
    """An artifact of `payload` in format `version` with a right length and checksum, so damage reaches the codec."""
    return b"\x89TELOS\r\n" + struct.pack("<4sIQ", version, len(payload), fnv1a(payload)) + payload


def verdicts(binary, listing, extra=()):
    run = subprocess.run([binary, *extra, "--list", listing], capture_output=True, text=True, timeout=600)
    return dict(reversed(line.split("\t", 1)) for line in run.stdout.splitlines()), run


def damage(rng, artifact, kind):
    data = bytearray(artifact)
    payload = data[HEADER:]
    version = bytes(data[8:12])
    if kind == "truncate":
        return bytes(data[: rng.randrange(len(data))])
    if kind == "raw":  # header and payload damage, checksum left alone
        for _ in range(rng.randint(1, 3)):
            data[rng.randrange(min(len(data), 64) if rng.random() < 0.5 else len(data))] = rng.randrange(256)
        return bytes(data)
    if kind == "sealed-truncate":
        return seal(version, bytes(payload[: rng.randrange(len(payload))]))
    if kind == "sealed-insert":
        at = rng.randrange(len(payload) + 1)
        return seal(version, bytes(payload[:at] + bytes(rng.choices(range(256), k=rng.randint(1, 4))) + payload[at:]))
    if kind == "sealed-delete":
        at = rng.randrange(len(payload))
        return seal(version, bytes(payload[:at] + payload[at + rng.randint(1, 4) :]))
    if kind == "sealed-deep":  # Negate(Negate(...)): past the depth limit, or cut short of it
        return seal(version, bytes([1, 4, 4]) + b"main\0\0" + bytes([0, 0, 0, 0, 1, 2]) + bytes([12]) * rng.choice([500, 1000, 1021, 1022, 1023, 5000]))
    for _ in range(rng.randint(1, 3)):  # sealed-flip
        payload[rng.randrange(len(payload))] ^= rng.choice([0x01, 0x80, 0xFF, 1 << rng.randrange(8)])
    return seal(version, bytes(payload))


KINDS = ["truncate", "raw", "sealed-truncate", "sealed-insert", "sealed-delete", "sealed-deep", "sealed-flip", "sealed-flip", "sealed-flip"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--telos", default=REPO)
    ap.add_argument("--bin", default=HERE / "out/artifact")
    ap.add_argument("--reference", default=Path(__file__).resolve().parent / "reference/artifact-ref/target/release/artifact-ref")
    ap.add_argument("--mutations", type=int, default=5000)
    ap.add_argument("--seed", type=int, default=20261222)
    ap.add_argument("--keep", help="keep the compiled artifacts in this directory")
    args = ap.parse_args()
    root = Path(args.telos)
    skip = {"target", "node_modules", ".git"}
    sources = sorted(p for p in root.rglob("*.telos") if not skip & set(p.relative_to(root).parts))
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(args.keep or tmp).resolve()
        out.mkdir(parents=True, exist_ok=True)

        def compile_one(path):
            target = out / (str(path.relative_to(root)).replace("/", "__") + "c")
            run = subprocess.run([root / "target/release/telos", "compile", "--out", target, path], capture_output=True, timeout=60)
            return target if run.returncode == 0 else None

        with ThreadPoolExecutor(2) as pool:
            compiled = [t for t in pool.map(compile_one, sources) if t]
        listing = Path(tmp) / "list"
        listing.write_text("".join(f"{p}\n" for p in compiled))
        blood, run = verdicts(args.bin, listing)
        ok = sum(blood.get(str(p)) == "ok" for p in compiled)
        size = sum(p.stat().st_size for p in compiled)
        print(f"programs: {len(sources)} .telos, {len(compiled)} compile; round trips byte for byte: {ok}/{len(compiled)} ({size} bytes)")
        for p in compiled:
            if blood.get(str(p)) != "ok":
                print(f"  {blood.get(str(p), 'no line (exit %d)' % run.returncode)}: {p.name}")

        rng = random.Random(args.seed)
        seeds = [p.read_bytes() for p in compiled]
        cases = Path(tmp) / "damaged"
        cases.mkdir()
        damaged = []
        for i in range(args.mutations):
            kind = KINDS[i % len(KINDS)]
            path = cases / f"{i:06}-{kind}"
            path.write_bytes(damage(rng, rng.choice(seeds), kind))
            damaged.append(path)
        listing.write_text("".join(f"{p}\n" for p in damaged))
        ours, run = verdicts(args.bin, listing)
        theirs, _ = verdicts(args.reference, listing)
        same = [p for p in damaged if ours.get(str(p)) is not None and ours.get(str(p)) == theirs[str(p)]]
        print(f"damaged artifacts: {len(damaged)}; same verdict, offset and reason as Rust: {len(same)}; Blood exit {run.returncode}{' (TRAPPED)' if run.returncode > 1 else ''}")
        tally = {}
        for p in damaged:
            verdict = theirs[str(p)].split(" at payload offset")[0].split(" (")[0].split(" version ")[0]
            tally[verdict] = tally.get(verdict, 0) + 1
        for verdict, n in sorted(tally.items(), key=lambda kv: -kv[1]):
            print(f"  {n:6} {verdict}")
        good = set(same)
        for p in [p for p in damaged if p not in good][:20]:
            print(f"  DIFFERS {p.name}\n    rust:  {theirs[str(p)]}\n    blood: {ours.get(str(p))}")
        if run.stderr:
            print(run.stderr[-2000:])
        return 0 if ok == len(compiled) and len(same) == len(damaged) else 1


sys.exit(main())
