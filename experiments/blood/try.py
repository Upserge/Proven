#!/usr/bin/env python3
"""Plays the same conversations with both versions and compares them: try.py BLOOD RUST FAKE_CLAUDE"""
import os, statistics, subprocess, sys, tempfile, time

blood, rust, claude = map(os.path.abspath, sys.argv[1:])
work = tempfile.mkdtemp()


def say(program, how, message, typed=""):
    start = time.perf_counter()
    r = subprocess.run([program, claude, how, message], cwd=work, input=typed.encode(), capture_output=True, timeout=60)
    return r.returncode, r.stdout.replace(b"\r\n", b"\n"), (time.perf_counter() - start) * 1000


wrong = 0
for how, message, typed, want in [
    ("allow", "hello", "", b"echo hello"),
    ("allow", "ask rm -rf /", "", b'"behavior":"allow","updatedInput":{"command":"rm -rf /","b":1,"a":2}'),
    ("deny", "ask rm -rf /", "", b'"behavior":"deny"'),
    ("ask", "ask x", "y\n", b'"behavior":"allow"'),
    ("ask", "ask x", "n\n", b'"behavior":"deny"'),
    ("ask", "ask x", "", b'"behavior":"deny"'),
    ("allow", "swap", "", b'"command":"safe"'),
    ("allow", "odd", "", b"does not support 'brand_new'"),
    ("allow", "junk", "", b"survived"),
]:
    a, b = say(blood, how, message, typed), say(rust, how, message, typed)
    good = a[0] == 0 and a[:2] == b[:2] and want in a[1]
    wrong += not good
    print("ok   " if good else "WRONG", how, message, repr(typed), "" if good else (a, b))

for name, message in [("start to finish", "hello"), ("100 MB reply", "flood 1500")]:
    for program in (blood, rust):
        runs = [say(program, "allow", message) for _ in range(9)]
        assert all(r[0] == 0 for r in runs)
        print(f"{name}: {os.path.basename(program)} {statistics.median(r[2] for r in runs):.0f} ms")
for program in (blood, rust):
    print(f"size: {os.path.basename(program)} {os.path.getsize(program)} bytes")
sys.exit(wrong > 0)
