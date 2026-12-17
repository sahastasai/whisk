#!/usr/bin/env python3
"""Replay the memory campaign and validate every physical edge of a stress result."""
import argparse
from collections import deque
from fractions import Fraction
import hashlib
import os
from pathlib import Path
import re
import shutil
import signal
import statistics
import tempfile
import time

CASES = {
    "distinct-8": [5, 11, 31, 47, 65, 95, 123, 191],
    "distinct-16": [5, 11, 17, 23, 31, 47, 61, 65, 77, 95, 109, 123, 143, 171, 191, 229],
    "distinct-32": [8 * i + 1 for i in range(32)],
    "periodic-48": [64, 128, 128] * 16,
    "periodic-512": [64, 128, 128, 192] * 128,
    "periodic-4096": [64, 128, 128, 192] * 1024,
    "periodic-32768": [64, 128, 128, 192] * 8192,
    "diverse-8192": [8 * i + 1 for i in range(32)] * 256,
    "periodic-44000": [64, 128, 128, 192] * 11000,
    "endpoint-32768": [0, 256] * 16384,
    "all-257": list(range(257)),
    "mixed-16384": list(range(256)) * 64,
}
NODE = re.compile(rb'    (\d+) \[ label = "([^"]+)"\]')
EDGE = re.compile(rb'    (\d+) -> (\d+) \[ label = "\(\)"\]')


def validate(payload, ticks):
    """Check the whole graph independently of the extractor and storage scheduler."""
    dot = payload.split(b"regularized mixer graph:\n", 1)[1]
    labels = []
    outgoing = []
    pending = []
    inputs = []
    for line in dot.splitlines():
        if match := NODE.fullmatch(line):
            node, label = match.groups()
            assert int(node) == len(labels)
            labels.append(label)
            outgoing.append([])
            pending.append(0)
            inputs.append([])
        elif match := EDGE.fullmatch(line):
            start, end = map(int, match.groups())
            outgoing[start].append(end)
            pending[end] += 1
        else:
            assert line in (b"digraph {", b"}", b""), line
    ready = deque(i for i, count in enumerate(pending) if count == 0)
    outputs = {}
    processed = 0
    mixes = 0
    reactants = 0
    while ready:
        node = ready.popleft()
        processed += 1
        label = labels[node]
        if label == b"mix":
            assert len(inputs[node]) == 2 and len(outgoing[node]) <= 2
            value = sum(inputs[node]) / 2
            mixes += 1
        elif label.startswith(b"output "):
            assert len(inputs[node]) == 1 and not outgoing[node]
            value = Fraction(label.split()[1].decode())
            assert value == inputs[node][0]
            outputs[node] = value
        else:
            kind, concentration, volume = label[1:-1].split()
            assert kind == b"fluid" and Fraction(volume.decode()) == 1
            value = Fraction(concentration.decode())
            assert value in (0, 1) and not inputs[node] and len(outgoing[node]) <= 1
            reactants += value == 1
        for consumer in outgoing[node]:
            inputs[consumer].append(value)
            pending[consumer] -= 1
            if pending[consumer] == 0:
                ready.append(consumer)
    assert processed == len(labels)
    assert [outputs[i] for i in sorted(outputs)] == [Fraction(tick, 256) for tick in ticks]
    cost = re.search(rb"regularized cost: .*? \((\d+) mixes, (\d+) reactants,", payload)
    assert tuple(map(int, cost.groups())) == (mixes, reactants)
    return re.search(rb"^regularized cost: (.+)$", payload, re.M)[1].decode()


def run(binary, ticks, args):
    args_list = [shutil.which("prlimit"), f"--as={args.limit_mib << 20}", "--", str(binary),
                 "--time-limit", "10", "--input-space", "0", "--input-space", "1"]
    if args.storage_cost is not None:
        args_list.extend(("--storage-unit-cost", str(args.storage_cost)))
    for tick in ticks:
        args_list.extend(("--target-concentration", str(tick / 256)))
    env = {**os.environ, "FLUIDO_JOBS": str(args.jobs)}
    with tempfile.TemporaryFile() as log:
        actions = [(os.POSIX_SPAWN_DUP2, log.fileno(), fd) for fd in (1, 2)]
        start = time.monotonic()
        pid = os.posix_spawn(args_list[0], args_list, env, file_actions=actions)
        proc = Path(f"/proc/{pid}")
        peak = 0
        timed_out = False
        while True:
            try:
                if proc.joinpath("exe").readlink() == binary:
                    status_text = proc.joinpath("status").read_text()
                    if match := re.search(r"^VmHWM:\s+(\d+)", status_text, re.M):
                        peak = max(peak, int(match[1]))
            except FileNotFoundError:
                pass
            ended, status, usage = os.wait4(pid, os.WNOHANG)
            if ended:
                break
            if time.monotonic() - start >= args.timeout:
                timed_out = True
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                _, status, usage = os.wait4(pid, 0)
                break
            time.sleep(0.002)
        seconds = time.monotonic() - start
        log.seek(0)
        payload = log.read()
    status = 124 if timed_out else os.waitstatus_to_exitcode(status)
    if not status:
        summary = validate(payload, ticks)
    elif b"\njoint cost " in payload:
        summary = "stopped after extraction"
    else:
        summary = "stopped before extraction reported a plan"
    return status, seconds, peak / 1024, hashlib.sha256(payload).hexdigest(), usage.ru_maxrss / 1024, summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", action="append", type=Path, required=True)
    parser.add_argument("--case", action="append", choices=CASES, required=True)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--jobs", type=int, default=8)
    parser.add_argument("--limit-mib", type=int, default=7168)
    parser.add_argument("--timeout", type=int, default=90)
    parser.add_argument("--storage-cost", type=float)
    args = parser.parse_args()
    binaries = [binary.resolve() for binary in args.binary]
    for case in args.case:
        samples = {binary: [] for binary in binaries}
        for i in range(args.runs):
            offset = i % len(binaries)
            for binary in binaries[offset:] + binaries[:offset]:
                sample = run(binary, CASES[case], args)
                samples[binary].append(sample)
                status, seconds, mib, digest, wait_rss, summary = sample
                print(f"{case} {binary.name} run={i + 1} status={status} "
                      f"seconds={seconds:.3f} rss_mib={mib:.2f} wait4_rss_mib={wait_rss:.2f} "
                      f"sha256={digest} result={summary}", flush=True)
        successful = [sample for runs in samples.values() for sample in runs if not sample[0]]
        print(f"{case} successful_output_hashes={len({sample[3] for sample in successful})}", flush=True)
        for binary, runs in samples.items():
            print(f"{case} {binary.name} median_seconds={statistics.median(r[1] for r in runs):.3f} "
                  f"max_rss_mib={max(r[2] for r in runs):.2f}", flush=True)


if __name__ == "__main__":
    main()
