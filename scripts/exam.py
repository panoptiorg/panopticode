#!/usr/bin/env python3
"""Scans the test programs of testdata/exam and counts the right and the wrong pairs.

A pair is "this call of api.Remote arrives at this call of api.Log". testdata/exam/truth.txt has the real pairs.
"""
import argparse
import collections
import gzip
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAM = ROOT / "testdata" / "exam"
TRUTH = EXAM / "truth.txt"
RULES = EXAM / "rules.toml"
SOURCE_RULE = "example.com/exam/api.Remote"
SINK_RULE = "example.com/exam/api.Log"
# The engine writes this note when it saw one type of an object arrive at a call. It is no guess.
SEEN_OBJECT = re.compile(r"^dispatch: .*one of several types$")


def all_packages():
    return sorted(p.name for p in EXAM.iterdir()
                  if p.is_dir() and p.name != "api" and next(p.rglob("*.go"), None))


def sets_of_packages():
    """package -> set in which it was written"""
    lines = (EXAM / "sets.txt").read_text().splitlines()
    return dict(line.split()[:2] for line in lines if line and not line.startswith("#"))


def chosen_packages(names, set_name):
    known = all_packages()
    unknown = sorted(set(names) - set(known))
    if unknown:
        sys.exit("exam.py: no package %s in %s" % (", ".join(unknown), EXAM))
    chosen = names or known
    if set_name:
        of = sets_of_packages()
        chosen = [p for p in chosen if of.get(p, "").startswith(set_name)]
        if not chosen:
            sys.exit("exam.py: no package of set %s; the sets are in %s" % (set_name, EXAM / "sets.txt"))
    return chosen


def pair_key(pair):
    return tuple((name, int(line)) for name, line in (place.rsplit(":", 1) for place in pair))


def read_truth():
    """A set of pairs (source "file:line", sink "file:line")."""
    if not TRUTH.is_file():
        sys.exit("exam.py: %s is missing; make it with --write-truth" % TRUTH)
    return {tuple(line.split()) for line in TRUTH.read_text().splitlines() if line}


def package_of(place):
    return place.split("/", 1)[0]


def run(command, cwd=None, timeout=900):
    return subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=timeout)


# ---- the truth

def test_functions(package):
    """Names of the functions `func T...()` in the top folder of the package."""
    names = []
    for file in sorted((EXAM / package).glob("*.go")):
        names += re.findall(r"^func (T\w*)\(\)\s*\{", file.read_text(), re.M)
    return names


RUNNER = """package main

import p "example.com/exam/%s"

func try(name string, test func()) {
	defer func() {
		if r := recover(); r != nil {
			println("PANIC", name, r)
		}
	}()
	test()
}

func main() {
%s}
"""


def write_truth(jobs):
    """Runs each test function and writes the pairs that arrive."""
    packages = all_packages()
    with tempfile.TemporaryDirectory(prefix="exam-truth-") as temp:
        copy = Path(temp) / "exam"
        shutil.copytree(EXAM, copy)
        for package in packages:
            calls = "".join('\ttry("%s", p.%s)\n' % (t, t) for t in test_functions(package))
            main = copy / "zz_run" / package / "main.go"
            main.parent.mkdir(parents=True)
            main.write_text(RUNNER % (package, calls))
        programs = Path(temp) / "bin"
        programs.mkdir()
        built = run(["go", "build", "-p", str(jobs), "-o", str(programs) + os.sep, "./zz_run/..."], cwd=copy)
        if built.returncode:
            sys.exit("exam.py: the programs do not build:\n" + built.stderr[-3000:])

        def one(package):
            done = run([str(programs / package)], timeout=120)
            if done.returncode:
                sys.exit("exam.py: package %s failed:\n%s" % (package, done.stderr[-2000:]))
            for line in done.stderr.splitlines():
                if line.startswith("PANIC"):
                    print("%s: a test function panics: %s" % (package, line[6:]), file=sys.stderr)
            return {tuple(line.split()) for line in done.stdout.splitlines() if line.strip()}

        with ThreadPoolExecutor(jobs) as pool:
            pairs = set().union(*pool.map(one, packages))
    lines = ["%s %s\n" % pair for pair in sorted(pairs, key=pair_key)]
    TRUTH.write_text("".join(lines))
    print("%d test functions, %d real pairs -> %s" % (
        sum(len(test_functions(p)) for p in packages), len(pairs), TRUTH))


# ---- the scan

def make_service(temp, package):
    """A module of its own with one package: each package is scanned as one program."""
    folder = temp / package
    shutil.copytree(EXAM / package, folder / package)
    api = (EXAM / "api").resolve()
    module = (EXAM / "go.mod").read_text().replace("=> ./api", '=> "%s"' % api)
    (folder / "go.mod").write_text(module)
    return folder


def pairs_of(findings_file):
    """(source, sink) -> (strong, guesses) from the findings of a service.

    The routes of `--format json` join all sources of one function, so the pairs come from the file of the engine.
    """
    with gzip.open(findings_file, "rt") as handle:
        data = json.load(handle)
    strings, files = data["strings"], data["files"]
    finding = {name: i for i, name in enumerate(data["finding_fields"])}
    source_field = {name: i for i, name in enumerate(data["source_fields"])}
    sink_field = {name: i for i, name in enumerate(data["sink_fields"])}
    pairs = {}
    for row in data["findings"]:
        source, sink = row[finding["source"]], row[finding["sink"]]
        if (strings[source[source_field["rule"]]] != SOURCE_RULE
                or strings[sink[sink_field["rule"]]] != SINK_RULE):
            continue
        pair = tuple("%s:%d" % (files[end[of["file"]]], end[of["line"]])
                     for end, of in ((source, source_field), (sink, sink_field)))
        guesses = [g for g in (strings[i] for i in row[finding["guesses"]]) if not SEEN_OBJECT.match(g)]
        strong = not guesses
        if pair not in pairs or (strong and not pairs[pair][0]):
            pairs[pair] = (strong, guesses)
    return pairs


def scan(packages, options, temp):
    """package -> pairs, or a text that says why there is no result. One call of `scan` for all packages."""
    folders = [make_service(temp / "code", package) for package in packages]
    results = temp / "results"
    command = [options.panopticode, "scan", *map(str, folders), "--results", str(results),
               "--go-frontend", options.go_frontend, "--rules", str(RULES), "--jobs", str(options.jobs),
               # api is the edge of each program: its code is no part of the scan
               "--leave-out", r"^example\.com/exam/api$", "--format", "json", "--guesses"]
    log = temp / "scan.log"
    try:
        with open(log, "w") as errors:
            done = subprocess.run(command, stdout=subprocess.DEVNULL, stderr=errors)
    except FileNotFoundError:
        sys.exit("exam.py: there is no program %s; give it with --panopticode" % options.panopticode)
    said = "exit code %d\n%s" % (done.returncode, log.read_text()[-2000:])

    def one(package):
        findings = results / package / "routes.json.gz"
        return pairs_of(findings) if findings.is_file() else said

    return {package: one(package) for package in packages}


# ---- the report

COLUMNS = "tests", "real", "found strong", "found all", "false strong", "false all"


def counts(package, truth, pairs):
    real = {p for p in truth if package_of(p[1]) == package}
    strong = {p for p, (is_strong, _) in pairs.items() if is_strong}
    return (len(test_functions(package)), len(real), len(strong & real), len(set(pairs) & real),
            len(strong - real), len(set(pairs) - real))


def table(rows):
    width = max(len(name) for name, _ in rows)
    print(" ".join([" " * width] + ["%12s" % c for c in COLUMNS]))
    for name, numbers in rows:
        print(" ".join([name.ljust(width)] + ["%12d" % n for n in numbers]))


def source_line(place):
    name, line = place.rsplit(":", 1)
    lines = (EXAM / name).read_text().splitlines()
    return lines[int(line) - 1].strip()[:80]


def test_of(place):
    """The function around a place."""
    name, line = place.rsplit(":", 1)
    before = (EXAM / name).read_text().splitlines()[:int(line)]
    for text in reversed(before):
        found = re.match(r"func (?:\([^)]*\) )?(\w+)", text)
        if found:
            return found.group(1)
    return "?"


def show(kind, truth, results):
    pairs = {}
    for result in results.values():
        pairs.update(result)
    real = {p for p in truth if package_of(p[1]) in results}
    if kind == "lost":
        wrong = real - set(pairs)
    else:
        wrong = {p for p, (strong, _) in pairs.items() if p not in real and (strong or kind == "false")}
    for pair in sorted(wrong, key=pair_key):
        source, sink = pair
        text = "%s %s -> %s in %s\n    source: %s\n    sink:   %s" % (
            kind, source, sink, test_of(sink), source_line(source), source_line(sink))
        for guess in pairs.get(pair, (True, []))[1][:3]:
            text += "\n    guess:  %s" % guess[:110]
        print(text)


def arguments():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("packages", nargs="*", metavar="PACKAGE", help="only these packages, one line for each")
    parser.add_argument("--panopticode", default="panopticode", help="the program to measure")
    parser.add_argument("--go-frontend", default=os.environ.get("PANOPTI_GO_FRONTEND", "pc-fe"),
                        help="the Go frontend")
    parser.add_argument("--set", help="only the packages of this set, for example v or w1")
    parser.add_argument("--show", choices=["lost", "false", "false-sure"],
                        help="print each wrong pair; false-sure: the false pairs of the strong routes")
    parser.add_argument("--jobs", type=int, default=4, help="processes at the same time")
    parser.add_argument("--min-found", type=int, metavar="N",
                        help="fail when the strong routes have fewer real pairs than this")
    parser.add_argument("--max-false", type=int, metavar="N",
                        help="fail when the strong routes have more false pairs than this")
    parser.add_argument("--write-truth", action="store_true", help="run the programs and write truth.txt")
    return parser.parse_args()


def main():
    options = arguments()
    if options.write_truth:
        write_truth(options.jobs)
        return 0
    start = time.time()
    packages = chosen_packages(options.packages, options.set)
    truth = read_truth()
    with tempfile.TemporaryDirectory(prefix="exam-") as temp:
        results = scan(packages, options, Path(temp).resolve())
    failed = {p: r for p, r in results.items() if isinstance(r, str)}
    good = {p: r for p, r in results.items() if p not in failed}
    for package, why in sorted(failed.items()):
        print("NO RESULT %s: %s" % (package, why), file=sys.stderr)
    if options.show:
        show(options.show, truth, good)
    rows = {p: counts(p, truth, r) for p, r in good.items()}
    lines = [(p, rows[p]) for p in packages if p in rows] if options.packages else []
    total = collections.Counter()
    for numbers in rows.values():
        total.update(dict(enumerate(numbers)))
    lines.append(("all", tuple(total[i] for i in range(len(COLUMNS)))))
    table(lines)
    print("%d packages, %d without result, %.0f s" % (len(packages), len(failed), time.time() - start))
    found, false = (total[COLUMNS.index(name)] for name in ("found strong", "false strong"))
    worse = []
    if options.min_found is not None and found < options.min_found:
        worse.append("the strong routes have %d real pairs, fewer than %d" % (found, options.min_found))
    if options.max_false is not None and false > options.max_false:
        worse.append("the strong routes have %d false pairs, more than %d" % (false, options.max_false))
    for sentence in worse:
        print("exam.py: " + sentence, file=sys.stderr)
    return 1 if failed or worse else 0


if __name__ == "__main__":
    sys.exit(main())
