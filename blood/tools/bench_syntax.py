"""Throughput of the Blood and Rust dump binaries: python3 -I tools/bench_syntax.py [--mb N] [--runs N]"""
import argparse, importlib.util, os, statistics, subprocess, time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("parity_syntax", os.path.join(HERE, "parity_syntax.py"))
syntax = importlib.util.module_from_spec(spec)
spec.loader.exec_module(syntax)
ap = argparse.ArgumentParser()
ap.add_argument("--mb", type=float, default=40)
ap.add_argument("--runs", type=int, default=7)
ap.add_argument("--blood", default=os.path.join(syntax.REPO, "blood/out/dump"))
ap.add_argument("--rust", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/release/examples/dump"))
args = ap.parse_args()

groups = list(syntax.build_groups(0, 1).values())
real = [s for g in groups[:4] for s in g]
answers = syntax.answers(syntax.run(args.rust, [s or " " for s in real])[1])
good = [s for s, a in zip(real, answers) if a.startswith("ok ")]
size = sum(len(s.encode()) + 1 for s in good)
times = max(1, round(args.mb * 1e6 / size))
inputs = {
    f"{len(good)} accepted programs x {times}, NUL-separated": "\0".join(good * times).encode(),
    f"the same as one source": ("\n".join(good * times)).encode(),
}
for name, data in inputs.items():
    print(f"{name}: {len(data) / 1e6:.1f} MB")
    with open("/tmp/bench_syntax.in", "wb") as f:
        f.write(data)
    took, cpu, peak = {}, {}, {}
    binaries = (("rust", args.rust), ("blood", args.blood))
    # Runs alternate, so that other load on the machine falls on both.
    for _ in range(args.runs):
        for label, binary in binaries:
            with open("/tmp/bench_syntax.in", "rb") as i, open(f"/tmp/bench_syntax.{label}", "wb") as o:
                t = time.perf_counter()
                pid = subprocess.Popen([binary], stdin=i, stdout=o)
                _, status, usage = os.wait4(pid.pid, 0)
                took.setdefault(label, []).append(time.perf_counter() - t)
                cpu.setdefault(label, []).append(usage.ru_utime + usage.ru_stime)
                peak[label] = usage.ru_maxrss / 1024
                assert status == 0
    outputs = [subprocess.run(["sha256sum", f"/tmp/bench_syntax.{l}"], capture_output=True).stdout[:64] for l, _ in binaries]
    medians = [statistics.median(took[l]) for l, _ in binaries]
    for l, _ in binaries:
        m = statistics.median(took[l])
        print(f"  {l:5}: median {m * 1000:.0f} ms of {args.runs} (min {min(took[l]) * 1000:.0f}, max {max(took[l]) * 1000:.0f}), cpu {statistics.median(cpu[l]) * 1000:.0f} ms, {len(data) / 1e6 / m:.1f} MB/s, peak {peak[l]:.0f} MB")
    print(f"  blood/rust: {medians[1] / medians[0]:.2f}x; same output: {outputs[0] == outputs[1]}, {os.path.getsize('/tmp/bench_syntax.rust') / 1e6:.0f} MB")
