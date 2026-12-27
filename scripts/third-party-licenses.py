#!/usr/bin/env python3
"""Prints the licenses of all Rust libraries in the program, for the archives of a release.

scripts/third-party-licenses.py x86_64-unknown-linux-musl > THIRD-PARTY-LICENSES.txt
"""
import collections
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FILES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")
LINE = "-" * 80


def libraries(target):
    """The packages that the program needs, without those that only its build or its tests need."""
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
               "--manifest-path", str(ROOT / "core" / "Cargo.toml")]
    found = json.loads(subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout)
    packages = {package["id"]: package for package in found["packages"]}
    needs = {node["id"]: [d["pkg"] for d in node["deps"] if any(kind["kind"] is None for kind in d["dep_kinds"])]
             for node in found["resolve"]["nodes"]}
    seen = set()
    waiting = [package["id"] for package in found["packages"] if package["name"] == "panopticode"]
    while waiting:
        package = waiting.pop()
        if package not in seen:
            seen.add(package)
            waiting += needs[package]
    # a package without a source is a part of this repository
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))


def texts_of(package):
    folder = Path(package["manifest_path"]).parent
    named = sorted(path for path in folder.iterdir() if path.name.upper().startswith(FILES))
    files = [file for path in named for file in ([path] if path.is_file() else sorted(path.iterdir()))]
    return [file.read_text(errors="replace").strip() for file in files]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    # many libraries have the same text
    libraries_of = collections.defaultdict(list)
    for package in libraries(sys.argv[1]):
        texts = texts_of(package)
        if not texts:
            sys.exit("%s %s has no license file" % (package["name"], package["version"]))
        for text in texts:
            libraries_of[text].append("%s %s (%s)" % (package["name"], package["version"], package["license"]))
    print("This program contains the libraries below. It also contains the Rust standard library (MIT or Apache-2.0,")
    print("https://www.rust-lang.org/policies/licenses) and, on Linux, musl (MIT, https://musl.libc.org).")
    for text, names in sorted(libraries_of.items(), key=lambda item: item[1]):
        print("\n".join(["", LINE, *names, LINE, "", text]))


if __name__ == "__main__":
    main()
