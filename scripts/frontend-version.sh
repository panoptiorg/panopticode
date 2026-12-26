#!/usr/bin/env bash
# Prints the version of the Go frontend that the Dockerfile installs. Prints nothing when this version has no release yet.
set -euo pipefail

cd "$(dirname "$0")/.."
repository=https://github.com/panoptiorg/panoptife-go
version=$(sed -n 's/^ARG FRONTEND=//p' Dockerfile)
# without an answer of the server this fails: a check that nobody runs must not look green
release=$(git ls-remote --tags "$repository" "refs/tags/$version")
if [ -n "$release" ]; then
    echo "$version"
else
    echo "::notice::$repository has no release $version yet, so this step checks nothing" >&2
fi
