#!/usr/bin/env python3
"""Run pinned Whisk experiment protocols and keep every output and measurement."""

import argparse
from dataclasses import dataclass
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import resource
import signal
import statistics
import subprocess
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parent))
from benchmark import CASES, LARGE_CASES, STRESS_CASES, Case, evaluate  # noqa: E402

REVISIONS = {
    "historical": "672f79fe523e02f3248125f64fef925820d4bacb",
    "initial": "449ab6cb5966939a5c82ea06f5275921f1d0943f",
    "grid": "e69fef88a9947ffe1d26120578993a230a2e73dd",
    "certified": "b4535d2346550da5bf0fdce3ba6f9b903aceeb9a",
    "batch": "cc5a19bb90e690a3371b2ede22f2beacf42e31f2",
    "current": "73821db558faee3ea2caa494651bb9b6419bfae3",
}
MEMORY_BYTES = 512 * 1024 * 1024
COST = re.compile(r"^(?:cost:|joint cost:|regularized cost:) .+$", re.M)


@dataclass(frozen=True)
class Trial:
    name: str
    revision: str
    jobs: int = 1
    mode: str = "cli"
    case: Case | None = None
    seconds: int = 10
    cap_seconds: int = 120
    cold: bool = False
    fixture: str | None = None
    diagnostic: bool = False
    equivalent: str | None = None


def scenarios():
    primary = dict(list(CASES.items())[:6])
    historical = [
        Trial("Old quarter", "historical", case=Case((64,)), seconds=t,
              cap_seconds=25, diagnostic=True) for t in (1, 5, 10)
    ]
    # The 2024 parser predates the 1/256 CLI grid. These specific arguments are decimal.
    historical.append(Trial("Old README sample", "historical", seconds=1,
                            cap_seconds=25, diagnostic=True))
    historical.append(Trial("New quarter", "current", case=Case((64,))))
    return {
        "quick": [Trial(name, "current", case=case) for name, case in CASES.items()],
        "historical": historical,
        "initial": [
            Trial(name, rev, jobs=jobs, case=case, cold=cold, equivalent=name)
            for name, case in primary.items()
            for rev, jobs, cold in (
                [("initial", 1, False), ("grid", 1, False)]
                + ([("grid", 2, False), ("grid", 1, True)] if len(case.targets) > 1 else [])
            )
        ],
        "certification": [
            Trial(name, rev, jobs=jobs, case=case, cold=cold, equivalent=name)
            for name, case in primary.items()
            for rev, jobs, cold in (
                [("grid", 1, False), ("certified", 1, False)]
                + ([("certified", 2, False), ("certified", 1, True)] if len(case.targets) > 1 else [])
            )
        ],
        "large": [
            Trial(name, rev, jobs=jobs, case=case, equivalent=name)
            for name, case in LARGE_CASES.items()
            for rev, jobs in (("certified", 1), ("batch", 1), ("batch", 4))
        ],
        "censored": [
            Trial(name, "initial", case=LARGE_CASES[name], cap_seconds=45, diagnostic=True)
            for name in ("Eight distinct", "64 identical")
        ],
        "parallel": [
            Trial(name, rev, jobs=jobs, case=case, equivalent=name)
            for name, case in (LARGE_CASES | STRESS_CASES).items()
            if name in ("Eight distinct", "Sixteen distinct", "32 distinct", "48 periodic")
            for rev, jobs in (("batch", 4), ("current", 4), ("current", 8))
        ],
        "stress": [Trial(name, "batch", jobs=4, case=case) for name, case in STRESS_CASES.items()],
        "robustness": [
            Trial(mode, rev, jobs=jobs, mode=mode, fixture=fixture, equivalent=mode)
            for mode, fixture in (("samples", "regularized-32-targets.dot"),
                                  ("corners", "21-mix-chain.dot"))
            for rev, jobs in (("batch", 1), ("current", 1), ("current", 4), ("current", 8))
        ],
    }


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def limits():
    resource.setrlimit(resource.RLIMIT_AS, (MEMORY_BYTES, MEMORY_BYTES))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def command(trial, binary):
    if trial.mode != "cli":
        return [str(binary), trial.mode]
    args = [str(binary), "--time-limit", str(trial.seconds)]
    if trial.case is None:
        return args + ["--input-space", "0", "--input-space", "0.04",
                       "--target-concentration", "0.01"]
    args.extend(trial.case.options)
    for source in trial.case.inputs:
        args.extend(["--input-space", str(source / 256)])
    for target in trial.case.targets:
        args.extend(["--target-concentration", str(target / 256)])
    return args


def validate(trial, code, timed_out, stdout, stderr):
    if trial.diagnostic:
        return {"diagnostic": True}
    if code != 0 or timed_out:
        if not timed_out and trial.case is not None and not trial.case.feasible:
            if "No valid mixer found" in stdout + stderr:
                return {"outcome": "no valid mixer"}
        raise RuntimeError(f"{trial.name}: unexpected exit {code}: {stderr.strip()}")
    if trial.mode != "cli":
        expected_name = {"samples": "monte-carlo-expected.hex", "corners": "corner-expected.hex"}
        expected = (HERE / "evidence" / expected_name[trial.mode]).read_text()
        if stdout != expected:
            raise ValueError(f"{trial.name}: split analysis differs from the archived bit pattern")
        seconds = re.search(r"^engine_seconds ([0-9.]+)$", stderr, re.M)
        return {"outcome": "bit-for-bit match", "rows": len(stdout.splitlines()),
                "engine_seconds": float(seconds[1]) if seconds else None}
    if not trial.case.feasible:
        raise ValueError(f"{trial.name}: unexpected feasible plan")
    expressions = re.findall(r"^(?:best expr:|target [^:]+:) (.+)$", stdout, re.M)
    supplies = {Fraction(tick, 256) for tick in trial.case.inputs}
    if [evaluate(expr, supplies) for expr in expressions] != [
        Fraction(tick, 256) for tick in trial.case.targets
    ]:
        raise ValueError(f"{trial.name}: wrong ordered targets, multiplicity, or stock leaves")
    costs = COST.findall(stdout)
    if not costs:
        raise ValueError(f"{trial.name}: missing cost")
    return {"outcome": "valid plan", "outputs": len(expressions), "cost_lines": costs}


def run_trial(out, suite, run, trial, binary, ordinal):
    prefix = f"{ordinal:04}-{suite}-{trial.revision}-j{trial.jobs}"
    stdout_path, stderr_path = (out / "raw" / f"{prefix}.{ext}" for ext in ("stdout", "stderr"))
    args = command(trial, binary)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FLUIDO_")}
    settings = {"FLUIDO_JOBS": str(trial.jobs)}
    if trial.cold:
        settings["FLUIDO_PRICE_CACHE"] = "0"
    env.update(settings)
    fixture = HERE / "fixtures" / trial.fixture if trial.fixture else None
    timed_out = threading.Event()
    with stdout_path.open("wb") as stdout, stderr_path.open("wb") as stderr:
        with fixture.open("rb") if fixture else open(os.devnull, "rb") as stdin:
            start = time.monotonic_ns()
            with subprocess.Popen(
                args, stdin=stdin, stdout=stdout, stderr=stderr, env=env,
                preexec_fn=limits, start_new_session=True,
            ) as child:
                def expire():
                    try:
                        os.killpg(child.pid, signal.SIGKILL)
                        timed_out.set()
                    except ProcessLookupError:
                        pass

                timer = threading.Timer(trial.cap_seconds, expire)
                timer.start()
                try:
                    _, status, usage = os.wait4(child.pid, 0)
                    elapsed = time.monotonic_ns() - start
                    child.returncode = os.waitstatus_to_exitcode(status)
                finally:
                    timer.cancel()
                    timer.join()
    error = None
    try:
        checked = validate(
            trial, child.returncode, timed_out.is_set(),
            stdout_path.read_text(errors="replace"), stderr_path.read_text(errors="replace"),
        )
    except (RuntimeError, ValueError, StopIteration) as exc:
        checked, error = {"outcome": "validation failed", "error": str(exc)}, str(exc)
    record = {
        "suite": suite, "query": trial.name, "run": run + 1, "revision": trial.revision,
        "jobs": trial.jobs, "cold": trial.cold, "argv": args, "environment": settings,
        "fixture": trial.fixture, "ticks": list(trial.case.targets) if trial.case else None,
        "input_ticks": list(trial.case.inputs) if trial.case else None,
        "wall_limit_seconds": trial.cap_seconds, "exit_code": child.returncode,
        "timed_out": timed_out.is_set(), "elapsed_ns": elapsed, "peak_rss_kib": usage.ru_maxrss,
        "stdout": str(stdout_path.relative_to(out)), "stdout_sha256": digest(stdout_path),
        "stderr": str(stderr_path.relative_to(out)), "stderr_sha256": digest(stderr_path),
        **checked,
    }
    return record, error


def about(command):
    try:
        return subprocess.check_output(command, text=True, stderr=subprocess.STDOUT, timeout=5).strip()
    except (OSError, subprocess.SubprocessError):
        return None


def cpu_details():
    raw = about(["lscpu", "-J"])
    if not raw:
        return {}
    fields = {"Architecture", "CPU(s)", "Model name", "Thread(s) per core",
              "Core(s) per socket", "Socket(s)"}
    return {row["field"].rstrip(":"): row["data"] for row in json.loads(raw)["lscpu"]
            if row["field"].rstrip(":") in fields}


def main():
    if sys.platform != "linux":
        raise SystemExit("This runner uses Linux ru_maxrss and RLIMIT_AS conventions.")
    parser = argparse.ArgumentParser(description=__doc__)
    protocols = scenarios()
    parser.add_argument("--build-root", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory for raw output and results")
    parser.add_argument("--suite", action="append", choices=protocols)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--match", help="run only query names containing this case-insensitive substring")
    parser.add_argument("--cpus", help="comma-separated Linux CPU IDs, inherited by the child")
    cfg = parser.parse_args()
    if cfg.runs < 1:
        parser.error("--runs must be positive")
    if cfg.cpus:
        os.sched_setaffinity(0, {int(cpu) for cpu in cfg.cpus.split(",")})
    root = cfg.build_root.resolve()
    suites = cfg.suite or ["quick"]
    selected = {
        name: [t for t in protocols[name] if not cfg.match or cfg.match.casefold() in t.name.casefold()]
        for name in suites
    }
    trials = [t for group in selected.values() for t in group]
    if not trials:
        parser.error("no matching trials")
    binaries = {
        (t.revision, t.mode == "cli"): (
            root / t.revision / "target" / "release" /
            ("fluido" if t.mode == "cli" else "examples/reproduce_split")
        ) for t in trials
    }
    for binary in binaries.values():
        if not binary.is_file() or not os.access(binary, os.X_OK):
            parser.error(f"missing executable: {binary}; see build.sh")
    out = cfg.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    (out / "raw").mkdir()
    info = {
        "utc_start": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "kernel": platform.release(), "machine": platform.machine(), "python": platform.python_version(),
        "cpu_affinity": sorted(os.sched_getaffinity(0)), "cpu": cpu_details(),
        "rustc_on_path": about(["rustc", "-Vv"]), "cargo_on_path": about(["cargo", "-V"]),
        "address_space_cap_bytes": MEMORY_BYTES,
        "binaries": [{"label": tag, "expected_revision": REVISIONS[tag],
                      "path": str(path), "sha256": digest(path)}
                     for (tag, _), path in binaries.items()],
        "fixtures": {t.fixture: digest(HERE / "fixtures" / t.fixture) for t in trials if t.fixture},
    }
    (out / "setup.json").write_text(json.dumps(info, indent=2) + "\n")
    groups, expected, errors = {}, {}, []
    ordinal = 0
    with (out / "runs.jsonl").open("w") as logfile:
        for suite, selection in selected.items():
            for name in dict.fromkeys(t.name for t in selection):
                variants = [t for t in selection if t.name == name]
                for run in range(cfg.runs):
                    start = run % len(variants)
                    for trial in variants[start:] + variants[:start]:
                        ordinal += 1
                        record, error = run_trial(
                            out, suite, run, trial, binaries[trial.revision, trial.mode == "cli"], ordinal
                        )
                        if trial.equivalent and "cost_lines" in record:
                            key = (suite, trial.equivalent)
                            if expected.setdefault(key, record["cost_lines"]) != record["cost_lines"]:
                                error = f"{suite}/{trial.name}: revisions returned different costs"
                            if suite == "parallel":
                                key = (suite, trial.equivalent, "stdout")
                                if expected.setdefault(key, record["stdout_sha256"]) != record["stdout_sha256"]:
                                    error = f"{suite}/{trial.name}: complete stdout differs"
                        if error:
                            errors.append(error)
                            record["validation_error"] = error
                        logfile.write(json.dumps(record) + "\n")
                        logfile.flush()
                        key = (suite, trial.name, trial.revision, trial.jobs, trial.cold, trial.seconds)
                        groups.setdefault(key, []).append(record)
    summary = []
    for key, rows in groups.items():
        summary.append({
            "suite": key[0], "query": key[1], "revision": key[2], "jobs": key[3],
            "cold": key[4], "rewrite_limit_seconds": key[5], "runs": len(rows),
            "median_wall_seconds": statistics.median(row["elapsed_ns"] for row in rows) / 1e9,
            "max_rss_mib": max(row["peak_rss_kib"] for row in rows) / 1024,
            "exit_codes": [row["exit_code"] for row in rows],
            "timeouts": sum(row["timed_out"] for row in rows),
        })
        if seconds := [row["engine_seconds"] for row in rows if row.get("engine_seconds") is not None]:
            summary[-1]["median_engine_seconds"] = statistics.median(seconds)
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    for error in errors:
        print(error, file=sys.stderr)
    print(f"{ordinal} runs recorded in {out}; {len(errors)} validation errors")
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())
