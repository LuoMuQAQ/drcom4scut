"""Recompute TideLink offline session statistics from individual observations."""
import argparse
import hashlib
from pathlib import Path
import re
from statistics import median

EXTRA = "ManagerPanic WorkerPanic DnsWait BlockedOpen NoRoute NoEap Night MissingDevice PartialSpawn LogDisabled LogUnwritable Rejected None".split()


def check(condition, reason):
    if not condition:
        raise ValueError(reason)


def stats(samples):
    values = sorted(samples)
    n = len(values)
    if not n:
        return (0, None, None, None)
    return (n, values[n // 2], values[(n - 1) * 95 // 100], values[-1])


def fields(line, names):
    parts = line.split()[1:]
    check(all(item.count("=") == 1 for item in parts), line)
    result = dict(item.split("=") for item in parts)
    check(len(result) == len(parts) and set(result) == set(names.split()), line)
    for key in result.keys() - {"kind", "role"}:
        check(result[key].isascii() and result[key].isdigit(), line)
        result[key] = int(result[key])
    return result


def verify(text, cycles, rounds, legacy=False):
    check(cycles >= 1 and rounds >= 1, "empty run")
    lines = iter(line for line in text.splitlines() if line and not line.startswith((
        "Authentication worker panicked; stopping session.", "Can't create log directory '")))
    def take(prefix):
        line = next(lines, "")
        check(line.startswith(prefix), f"expected {prefix!r}, got {line!r}")
        return line

    def sample(index):
        row = fields(take("sample "), "cycle threads handles private_bytes working_set cpu_100ns")
        check(row["cycle"] == index and row["threads"] > 0, row)
        return row

    sample(0)
    result = []
    for number in range(1, rounds + 1):
        if rounds > 1:
            check(take("round=") == f"round={number}/{rounds}", "round sequence")
        rows, resources = [], []
        for cycle, kind in enumerate(["None"] * cycles + EXTRA):
            names = "cycle kind elapsed_ms stop_ms ready_wakes fallback_wakes endpoints"
            row = fields(take("scenario "), names if legacy else names + " round role")
            role = "normal" if cycle < cycles else "fault" if cycle < cycles + 12 else "recovery"
            check(row["cycle"] == cycle and row["kind"] == kind, row)
            check(row["endpoints"] == 0 and row["elapsed_ms"] >= row["stop_ms"], row)
            if not legacy:
                check(row["role"] == role and row["round"] == number, row)
            if kind == "BlockedOpen":
                check(row["stop_ms"] >= 3000, row)
            if role == "normal":
                check(row["stop_ms"] < 3000, row)
            rows.append(row)
            resources.append(sample(cycle))
        delays = [row["stop_ms"] for row in rows]
        groups = dict(normal=delays[:cycles], fault=delays[cycles:-1], recovery=delays[-1:])
        header = f"cycles={cycles} + 13 fault/recovery scenarios; active endpoints=0"
        if legacy:
            mixed = [row["stop_ms"] for row in rows if row["kind"] in ("None", "LogDisabled", "LogUnwritable")]
            groups["legacy_mixed"] = mixed
            _, p50, p95, maximum = stats(mixed)
            header += f"; stop_ms p50={p50} p95={p95} max={maximum}"
        check(take("cycles=") == header, "cycle summary")
        for role, values in groups.items():
            n, p50, p95, maximum = stats(values)
            if not legacy:
                expected = f"stop_ms round={number} role={role} count={n} p50={p50} p95={p95} max={maximum}"
                check(take("stop_ms ") == expected, expected)
        result.append({
            "round": number, "stats": {k: stats(v) for k, v in groups.items()},
            "normal_elapsed_ms": sum(row["elapsed_ms"] for row in rows[:cycles]),
            "wakes_median": [median(row[key] for row in rows[:cycles]) for key in ("ready_wakes", "fallback_wakes")],
            "blocked_ms": delays[cycles+3], "normal_ms": groups["normal"],
            "log_handles": [res["handles"] for res in resources[cycles+9:cycles+11]],
            "samples": [resources[i] for i in sorted({0, cycles-1, cycles+12, *(i for i in [9,39,79] if i < cycles)})],
        })
    check(len(take("evidence=")) > 9 and next(lines, None) is None, "trailing or missing output")
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    parser.add_argument("--cycles", type=int, required=True)
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--legacy", action="store_true")
    args = parser.parse_args()
    data = args.path.read_bytes()
    text = data.decode("utf-16" if data.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig")
    print(args.path.name, hashlib.sha256(data).hexdigest())
    for record in verify(text, args.cycles, args.rounds, args.legacy):
        print(record)


if __name__ == "__main__":
    main()
