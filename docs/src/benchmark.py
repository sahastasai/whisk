#!/usr/bin/env python3
"""Compare two Whisk release binaries on Linux under a 512 MiB address-space cap."""

import argparse
from dataclasses import dataclass
from fractions import Fraction
import os
from pathlib import Path
import re
import resource
import statistics
import subprocess
import tempfile
import time


@dataclass(frozen=True)
class Case:
    targets: tuple[int, ...]
    inputs: tuple[int, ...] = (0, 256)
    options: tuple[str, ...] = ()
    feasible: bool = True


CASES = {
    "Stock": Case((0,)),
    "Half": Case((128,)),
    "Grid edge": Case((1,)),
    "Weighted": Case((95,), options=("--reactant-cost", "2")),
    "Three targets": Case((5, 31, 95)),
    "Repeated target": Case((64, 128, 128)),
    "Intermediate stock": Case((52, 104), inputs=(0, 208)),
    "Mixes cost zero": Case((128, 128), options=("--mixing-unit-cost", "0")),
    "Unavailable target": Case((1,), inputs=(0,), feasible=False),
}
LARGE_CASES = {
    "Eight distinct": Case((5, 11, 31, 47, 65, 95, 123, 191)),
    "Sixteen distinct": Case((5, 11, 17, 23, 31, 47, 61, 65, 77, 95, 109, 123, 143, 171, 191, 229)),
    "64 identical": Case((128,) * 64),
    "48 periodic": Case((64, 128, 128) * 16),
}
STRESS_CASES = {
    "32 distinct": Case(tuple(8 * k + 1 for k in range(32))),
    "256 identical": Case((128,) * 256),
}
MEMORY_LIMIT = 512 * 1024 * 1024


def limit_address_space():
    resource.setrlimit(resource.RLIMIT_AS, (MEMORY_LIMIT, MEMORY_LIMIT))


def evaluate(expression, supplies):
    tokens = iter(re.findall(r"[^()\s]+|[()]", expression))

    def read():
        if next(tokens) != "(":
            raise ValueError(expression)
        operation = next(tokens)
        if operation == "fluid":
            concentration = Fraction(next(tokens))
            volume = Fraction(next(tokens))
            if concentration not in supplies or volume != 1:
                raise ValueError(f"unavailable dispense in {expression}")
        elif operation == "mix":
            concentration = (read() + read()) / 2
        else:
            raise ValueError(f"unexpected operation {operation}")
        if next(tokens) != ")":
            raise ValueError(expression)
        return concentration

    result = read()
    if next(tokens, None) is not None:
        raise ValueError(expression)
    return result


def measure(binary, args, case, settings):
    env = {key: value for key, value in os.environ.items() if not key.startswith("FLUIDO_")}
    env.update(settings)
    with tempfile.TemporaryFile(mode="w+") as output:
        started = time.monotonic()
        with subprocess.Popen(
            [binary, *args], stdout=output, stderr=subprocess.STDOUT, env=env,
            preexec_fn=limit_address_space,
        ) as child:
            _, status, usage = os.wait4(child.pid, 0)
            elapsed = time.monotonic() - started
            child.returncode = os.waitstatus_to_exitcode(status)
        output.seek(0)
        report = output.read()
    if child.returncode:
        if not case.feasible and "No valid mixer found" in report:
            return elapsed, usage.ru_maxrss / 1024, [], ("No valid mixer found",)
        raise RuntimeError(report)
    if not case.feasible:
        raise ValueError(f"unexpected success:\n{report}")
    expressions = re.findall(r"^(?:best expr:|target [^:]+:) (.+)$", report, re.M)
    supplies = {Fraction(tick, 256) for tick in case.inputs}
    if [evaluate(expr, supplies) for expr in expressions] != [
        Fraction(tick, 256) for tick in case.targets
    ]:
        raise ValueError(f"wrong target concentrations:\n{report}")
    costs = tuple(re.findall(r"^(?:cost:|joint cost:|regularized cost:) .+$", report, re.M))
    if not costs:
        raise ValueError(f"missing cost:\n{report}")
    return elapsed, usage.ru_maxrss / 1024, expressions, costs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("optimized", type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--large", action="store_true")
    parser.add_argument("--jobs", type=int, choices=range(2, 9), default=2)
    parser.add_argument("--baseline-jobs", type=int, choices=range(1, 9), default=1)
    all_cases = CASES | LARGE_CASES | STRESS_CASES
    parser.add_argument("--case", choices=sorted(all_cases), action="append")
    config = parser.parse_args()
    if config.runs < 1:
        parser.error("--runs must be positive")
    for name in config.case or (LARGE_CASES if config.large else CASES):
        case = all_cases[name]
        command = ["--time-limit", "10", *case.options]
        for source in case.inputs:
            command.extend(["--input-space", str(source / 256)])
        for target in case.targets:
            command.extend(["--target-concentration", str(target / 256)])
        modes = {
            "baseline": (
                config.baseline.resolve(), {"FLUIDO_JOBS": str(config.baseline_jobs)}
            ),
            "direct": (config.optimized.resolve(), {"FLUIDO_JOBS": "1"}),
        }
        if len(case.targets) > 1:
            modes.update({
                f"direct/{config.jobs} jobs": (
                    config.optimized.resolve(), {"FLUIDO_JOBS": str(config.jobs)}
                ),
                "direct/cold": (
                    config.optimized.resolve(),
                    {"FLUIDO_JOBS": "1", "FLUIDO_PRICE_CACHE": "0"},
                ),
            })
        results = {mode: [] for mode in modes}
        for _ in range(config.runs):
            for mode, (binary, settings) in modes.items():
                results[mode].append(measure(binary, command, case, settings))
        reference = results["direct"][0][2:]
        if any(run[2:] != reference for mode, runs in results.items()
               if mode != "baseline" for run in runs):
            raise ValueError(f"{name}: optimized modes returned different plans or costs")
        if any(run[3] != reference[1] for run in results["baseline"]):
            raise ValueError(f"{name}: baseline and optimized costs differ")
        for mode, runs in results.items():
            elapsed = statistics.median(run[0] for run in runs)
            peak = max(run[1] for run in runs)
            print(f"{name:16} {mode:14} {elapsed:6.3f} s {peak:5.1f} MiB", *runs[0][3], flush=True)


if __name__ == "__main__":
    main()
