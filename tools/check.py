#!/usr/bin/env python3
"""Runs Pintos tests in QEMU for arm64 and/or x86_64 and verifies output.

Usage:
  tools/check.py [--arch arm64|x86_64|both] TEST [TEST...]
  tools/check.py [--arch arm64|x86_64|both] --all
  tools/check.py [--arch arm64|x86_64|both] --fs-smoke
"""

import os
import platform
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
KAIST = os.path.join(os.path.dirname(ROOT), "pintos-kaist")

ALARM_TESTS = {"alarm-single": 1, "alarm-multiple": 7}
FIFO_TEST = "priority-fifo"

# Complete list of the 18 threads tests built into the kernel.
ALL_THREADS_TESTS = [
    "alarm-single",
    "alarm-multiple",
    "alarm-simultaneous",
    "alarm-priority",
    "alarm-zero",
    "alarm-negative",
    "priority-change",
    "priority-donate-one",
    "priority-donate-multiple",
    "priority-donate-multiple2",
    "priority-donate-nest",
    "priority-donate-sema",
    "priority-donate-lower",
    "priority-donate-chain",
    "priority-fifo",
    "priority-preempt",
    "priority-sema",
    "priority-condvar",
]

# Built-in expected output blocks (so check.py works standalone without
# requiring an external ../pintos-kaist checkout).
BUILTIN_EXPECTED: dict[str, list[str]] = {
    "alarm-simultaneous": [
        "(alarm-simultaneous) begin",
        "(alarm-simultaneous) Creating 3 threads to sleep 5 times each.",
        "(alarm-simultaneous) Each thread sleeps 10 ticks each time.",
        "(alarm-simultaneous) Within an iteration, all threads should wake up on the same tick.",
        "(alarm-simultaneous) iteration 0, thread 0: woke up after 10 ticks",
        "(alarm-simultaneous) iteration 0, thread 1: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 0, thread 2: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 1, thread 0: woke up 10 ticks later",
        "(alarm-simultaneous) iteration 1, thread 1: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 1, thread 2: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 2, thread 0: woke up 10 ticks later",
        "(alarm-simultaneous) iteration 2, thread 1: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 2, thread 2: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 3, thread 0: woke up 10 ticks later",
        "(alarm-simultaneous) iteration 3, thread 1: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 3, thread 2: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 4, thread 0: woke up 10 ticks later",
        "(alarm-simultaneous) iteration 4, thread 1: woke up 0 ticks later",
        "(alarm-simultaneous) iteration 4, thread 2: woke up 0 ticks later",
        "(alarm-simultaneous) end",
    ],
    "alarm-priority": [
        "(alarm-priority) begin",
        "(alarm-priority) Thread priority 30 woke up.",
        "(alarm-priority) Thread priority 29 woke up.",
        "(alarm-priority) Thread priority 28 woke up.",
        "(alarm-priority) Thread priority 27 woke up.",
        "(alarm-priority) Thread priority 26 woke up.",
        "(alarm-priority) Thread priority 25 woke up.",
        "(alarm-priority) Thread priority 24 woke up.",
        "(alarm-priority) Thread priority 23 woke up.",
        "(alarm-priority) Thread priority 22 woke up.",
        "(alarm-priority) Thread priority 21 woke up.",
        "(alarm-priority) end",
    ],
    "alarm-zero": [
        "(alarm-zero) begin",
        "(alarm-zero) PASS",
        "(alarm-zero) end",
    ],
    "alarm-negative": [
        "(alarm-negative) begin",
        "(alarm-negative) PASS",
        "(alarm-negative) end",
    ],
    "priority-change": [
        "(priority-change) begin",
        "(priority-change) Creating a high-priority thread 2.",
        "(priority-change) Thread 2 now lowering priority.",
        "(priority-change) Thread 2 should have just lowered its priority.",
        "(priority-change) Thread 2 exiting.",
        "(priority-change) Thread 2 should have just exited.",
        "(priority-change) end",
    ],
    "priority-donate-one": [
        "(priority-donate-one) begin",
        "(priority-donate-one) This thread should have priority 32.  Actual priority: 32.",
        "(priority-donate-one) This thread should have priority 33.  Actual priority: 33.",
        "(priority-donate-one) acquire2: got the lock",
        "(priority-donate-one) acquire2: done",
        "(priority-donate-one) acquire1: got the lock",
        "(priority-donate-one) acquire1: done",
        "(priority-donate-one) acquire2, acquire1 must already have finished, in that order.",
        "(priority-donate-one) This should be the last line before finishing this test.",
        "(priority-donate-one) end",
    ],
    "priority-donate-multiple": [
        "(priority-donate-multiple) begin",
        "(priority-donate-multiple) Main thread should have priority 32.  Actual priority: 32.",
        "(priority-donate-multiple) Main thread should have priority 33.  Actual priority: 33.",
        "(priority-donate-multiple) Thread b acquired lock b.",
        "(priority-donate-multiple) Thread b finished.",
        "(priority-donate-multiple) Thread b should have just finished.",
        "(priority-donate-multiple) Main thread should have priority 32.  Actual priority: 32.",
        "(priority-donate-multiple) Thread a acquired lock a.",
        "(priority-donate-multiple) Thread a finished.",
        "(priority-donate-multiple) Thread a should have just finished.",
        "(priority-donate-multiple) Main thread should have priority 31.  Actual priority: 31.",
        "(priority-donate-multiple) end",
    ],
    "priority-donate-multiple2": [
        "(priority-donate-multiple2) begin",
        "(priority-donate-multiple2) Main thread should have priority 34.  Actual priority: 34.",
        "(priority-donate-multiple2) Main thread should have priority 36.  Actual priority: 36.",
        "(priority-donate-multiple2) Main thread should have priority 36.  Actual priority: 36.",
        "(priority-donate-multiple2) Thread b acquired lock b.",
        "(priority-donate-multiple2) Thread b finished.",
        "(priority-donate-multiple2) Thread a acquired lock a.",
        "(priority-donate-multiple2) Thread a finished.",
        "(priority-donate-multiple2) Thread c finished.",
        "(priority-donate-multiple2) Threads b, a, c should have just finished, in that order.",
        "(priority-donate-multiple2) Main thread should have priority 31.  Actual priority: 31.",
        "(priority-donate-multiple2) end",
    ],
    "priority-donate-nest": [
        "(priority-donate-nest) begin",
        "(priority-donate-nest) Low thread should have priority 32.  Actual priority: 32.",
        "(priority-donate-nest) Low thread should have priority 33.  Actual priority: 33.",
        "(priority-donate-nest) Medium thread should have priority 33.  Actual priority: 33.",
        "(priority-donate-nest) Medium thread got the lock.",
        "(priority-donate-nest) High thread got the lock.",
        "(priority-donate-nest) High thread finished.",
        "(priority-donate-nest) High thread should have just finished.",
        "(priority-donate-nest) Middle thread finished.",
        "(priority-donate-nest) Medium thread should just have finished.",
        "(priority-donate-nest) Low thread should have priority 31.  Actual priority: 31.",
        "(priority-donate-nest) end",
    ],
    "priority-donate-sema": [
        "(priority-donate-sema) begin",
        "(priority-donate-sema) Thread L acquired lock.",
        "(priority-donate-sema) Thread L downed semaphore.",
        "(priority-donate-sema) Thread H acquired lock.",
        "(priority-donate-sema) Thread H finished.",
        "(priority-donate-sema) Thread M finished.",
        "(priority-donate-sema) Thread L finished.",
        "(priority-donate-sema) Main thread finished.",
        "(priority-donate-sema) end",
    ],
    "priority-donate-lower": [
        "(priority-donate-lower) begin",
        "(priority-donate-lower) Main thread should have priority 41.  Actual priority: 41.",
        "(priority-donate-lower) Lowering base priority...",
        "(priority-donate-lower) Main thread should have priority 41.  Actual priority: 41.",
        "(priority-donate-lower) acquire: got the lock",
        "(priority-donate-lower) acquire: done",
        "(priority-donate-lower) acquire must already have finished.",
        "(priority-donate-lower) Main thread should have priority 21.  Actual priority: 21.",
        "(priority-donate-lower) end",
    ],
    "priority-donate-chain": [
        "(priority-donate-chain) begin",
        "(priority-donate-chain) main got lock.",
        "(priority-donate-chain) main should have priority 3.  Actual priority: 3.",
        "(priority-donate-chain) main should have priority 6.  Actual priority: 6.",
        "(priority-donate-chain) main should have priority 9.  Actual priority: 9.",
        "(priority-donate-chain) main should have priority 12.  Actual priority: 12.",
        "(priority-donate-chain) main should have priority 15.  Actual priority: 15.",
        "(priority-donate-chain) main should have priority 18.  Actual priority: 18.",
        "(priority-donate-chain) main should have priority 21.  Actual priority: 21.",
        "(priority-donate-chain) thread 1 got lock",
        "(priority-donate-chain) thread 1 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 2 got lock",
        "(priority-donate-chain) thread 2 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 3 got lock",
        "(priority-donate-chain) thread 3 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 4 got lock",
        "(priority-donate-chain) thread 4 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 5 got lock",
        "(priority-donate-chain) thread 5 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 6 got lock",
        "(priority-donate-chain) thread 6 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 7 got lock",
        "(priority-donate-chain) thread 7 should have priority 21. Actual priority: 21",
        "(priority-donate-chain) thread 7 finishing with priority 21.",
        "(priority-donate-chain) interloper 7 finished.",
        "(priority-donate-chain) thread 6 finishing with priority 18.",
        "(priority-donate-chain) interloper 6 finished.",
        "(priority-donate-chain) thread 5 finishing with priority 15.",
        "(priority-donate-chain) interloper 5 finished.",
        "(priority-donate-chain) thread 4 finishing with priority 12.",
        "(priority-donate-chain) interloper 4 finished.",
        "(priority-donate-chain) thread 3 finishing with priority 9.",
        "(priority-donate-chain) interloper 3 finished.",
        "(priority-donate-chain) thread 2 finishing with priority 6.",
        "(priority-donate-chain) interloper 2 finished.",
        "(priority-donate-chain) thread 1 finishing with priority 3.",
        "(priority-donate-chain) interloper 1 finished.",
        "(priority-donate-chain) main finishing with priority 0.",
        "(priority-donate-chain) end",
    ],
    "priority-preempt": [
        "(priority-preempt) begin",
        "(priority-preempt) Thread high-priority iteration 0",
        "(priority-preempt) Thread high-priority iteration 1",
        "(priority-preempt) Thread high-priority iteration 2",
        "(priority-preempt) Thread high-priority iteration 3",
        "(priority-preempt) Thread high-priority iteration 4",
        "(priority-preempt) Thread high-priority done!",
        "(priority-preempt) The high-priority thread should have already completed.",
        "(priority-preempt) end",
    ],
    "priority-sema": [
        "(priority-sema) begin",
        "(priority-sema) Thread priority 30 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 29 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 28 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 27 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 26 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 25 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 24 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 23 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 22 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) Thread priority 21 woke up.",
        "(priority-sema) Back in main thread.",
        "(priority-sema) end",
    ],
    "priority-condvar": [
        "(priority-condvar) begin",
        "(priority-condvar) Thread priority 23 starting.",
        "(priority-condvar) Thread priority 22 starting.",
        "(priority-condvar) Thread priority 21 starting.",
        "(priority-condvar) Thread priority 30 starting.",
        "(priority-condvar) Thread priority 29 starting.",
        "(priority-condvar) Thread priority 28 starting.",
        "(priority-condvar) Thread priority 27 starting.",
        "(priority-condvar) Thread priority 26 starting.",
        "(priority-condvar) Thread priority 25 starting.",
        "(priority-condvar) Thread priority 24 starting.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 30 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 29 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 28 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 27 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 26 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 25 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 24 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 23 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 22 woke up.",
        "(priority-condvar) Signaling...",
        "(priority-condvar) Thread priority 21 woke up.",
        "(priority-condvar) end",
    ],
}

TIMEOUT = {"alarm-priority": 120, "alarm-multiple": 120}


class TestFailure(Exception):
    pass


def pintos_cmd_prefix(arch: str) -> list[str]:
    cmd = ["python3", os.path.join(HERE, "pintos.py"), "--arch", arch]
    if arch == "arm64":
        cmd += ["--kernel", os.path.join(ROOT, "build", "arm64", "kernel.elf")]
    else:
        dsk = os.path.join(ROOT, "build", "x86_64", "os.dsk")
        if not os.path.exists(dsk):
            dsk = os.path.join(ROOT, "build", "os.dsk")
        cmd += ["--disk", dsk]
    return cmd


def run_qemu(arch: str, test: str) -> str:
    cmd = [
        *pintos_cmd_prefix(arch),
        "--timeout", str(TIMEOUT.get(test, 90)),
        "--", "-q", "-threads-tests", "run", test,
    ]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    return proc.stdout + proc.stderr


def run_fs_smoke(arch: str) -> None:
    cmd = [
        *pintos_cmd_prefix(arch),
        "--fs-disk", "4",
        "--timeout", "60",
        "--", "-q", "-f", "ls",
    ]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    out = proc.stdout + proc.stderr
    common_checks(out)
    if "Formatting file system...done." not in out:
        raise TestFailure("missing 'Formatting file system...done.'")
    if "hd0:1:" not in out:
        raise TestFailure("hd0:1 disk not detected")


def common_checks(out: str) -> None:
    if "PANIC" in out:
        line = next(l for l in out.splitlines() if "PANIC" in l)
        raise TestFailure(f"kernel panic: {line[line.index('PANIC'):][:120]}")
    if "FAIL" in out:
        line = next(l for l in out.splitlines() if "FAIL" in l)
        raise TestFailure(f"FAIL keyword: {line}")
    if "TIMEOUT" in out:
        raise TestFailure("TIMEOUT")
    if out.count("Pintos booting") != 1:
        raise TestFailure(
            f"boot count {out.count('Pintos booting')} (expected 1; possible triple fault/hang)"
        )
    if "Boot complete" not in out:
        raise TestFailure('no "Boot complete" message')
    if not re.search(r"Timer: \d+ ticks", out):
        raise TestFailure('no "Timer: N ticks" message')
    if "Powering off" not in out:
        raise TestFailure('no "Powering off" message')


def extract_body(out: str) -> list[str]:
    lines = out.splitlines()
    begin_name = None
    begin = 0
    for i, l in enumerate(lines):
        m = re.match(r"^\(([\w.-]+)\) begin$", l)
        if m:
            begin_name = m.group(1)
            begin = i
            break
    if begin_name is None:
        raise TestFailure("missing (test) begin/end markers")
    end = None
    for i, l in enumerate(lines):
        if l == f"({begin_name}) end":
            end = i
    if end is None:
        raise TestFailure("missing (test) end marker")
    return lines[begin : end + 1]


def ck_expected(test: str) -> list[str]:
    ck_path = os.path.join(KAIST, "tests", "threads", f"{test}.ck")
    if os.path.exists(ck_path):
        with open(ck_path) as f:
            text = f.read()
        m = re.search(r"<<'EOF'\];?\n(.*?)\nEOF\n", text, re.S) or re.search(
            r"<<'EOF'[^\n]*\n(.*?)\nEOF\n", text, re.S
        )
        if m:
            return m.group(1).splitlines()
    if test in BUILTIN_EXPECTED:
        return BUILTIN_EXPECTED[test]
    raise TestFailure(f"no expected output defined for {test}")


def check_expected(test: str, body: list[str]) -> None:
    expected = ck_expected(test)
    for i, (got, want) in enumerate(zip(body, expected)):
        if got != want:
            raise TestFailure(f"line {i}: got `{got}', want `{want}'")
    if len(body) != len(expected):
        raise TestFailure(f"{len(body)} output lines, {len(expected)} expected")


def check_alarm(iterations: int, body: list[str]) -> None:
    products = sorted(
        (i + 1) * (t + 1) * 10 for i in range(iterations) for t in range(5)
    )
    for line in body:
        if re.search(r"out of order", line, re.I):
            raise TestFailure(line)
        m = re.search(r"product=(\d+)$", line)
        if not m:
            continue
        p = int(m.group(1))
        if not products:
            raise TestFailure("too many wakeups")
        q = products.pop(0)
        if p != q:
            raise TestFailure(f"out of order wakeups ({p} vs. {q})")
    if products:
        raise TestFailure(f"{len(products)} fewer wakeups than expected")


def check_fifo(body: list[str]) -> None:
    thread_cnt, iter_cnt = 16, 16
    iterations = [l for l in body if "iteration:" in l]
    if not iterations:
        raise TestFailure("no iterations found")
    numbering = [int(n) for n in iterations[0].split() if n.isdigit()]
    if len(numbering) != thread_cnt:
        raise TestFailure(f"first iteration lists {len(numbering)} threads")
    if sorted(numbering) != list(range(thread_cnt)):
        raise TestFailure("first iteration does not list all threads")
    for i, it in enumerate(iterations[1:], start=1):
        if it != iterations[0]:
            raise TestFailure(f"iteration {i} differs from iteration 0")
    if len(iterations) != iter_cnt:
        raise TestFailure(f"{len(iterations)} iterations, {iter_cnt} expected")


def check_one(arch: str, test: str) -> None:
    out = run_qemu(arch, test)
    common_checks(out)
    body = extract_body(out)
    if test in ALARM_TESTS:
        check_alarm(ALARM_TESTS[test], body)
    elif test == FIFO_TEST:
        check_fifo(body)
    else:
        check_expected(test, body)


def default_arch() -> str:
    return "arm64" if platform.machine().lower() in ("arm64", "aarch64") else "x86_64"


def main() -> None:
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)

    arches = [default_arch()]
    fs_smoke = False
    tests: list[str] = []

    i = 0
    while i < len(args):
        if args[i] == "--arch" and i + 1 < len(args):
            a = args[i + 1]
            if a == "both":
                arches = ["arm64", "x86_64"]
            elif a in ("arm64", "aarch64"):
                arches = ["arm64"]
            elif a == "x86_64":
                arches = ["x86_64"]
            else:
                sys.exit(f"unknown arch: {a}")
            i += 2
        elif args[i] == "--all":
            tests = list(ALL_THREADS_TESTS)
            i += 1
        elif args[i] == "--fs-smoke":
            fs_smoke = True
            i += 1
        elif args[i] == "--threads":
            i += 1
        else:
            tests.append(args[i])
            i += 1

    failures = 0
    for arch in arches:
        if fs_smoke:
            try:
                run_fs_smoke(arch)
                print(f"[{arch}] PASS fs-smoke (FAT format + disk I/O)")
            except TestFailure as e:
                failures += 1
                print(f"[{arch}] FAIL fs-smoke: {e}")

        for test in tests:
            try:
                check_one(arch, test)
                print(f"[{arch}] PASS {test}")
            except TestFailure as e:
                failures += 1
                print(f"[{arch}] FAIL {test}: {e}")

    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
