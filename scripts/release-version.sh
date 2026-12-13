#!/bin/sh
# Print the version of the workspace (the version in [workspace.package] of
# Cargo.toml). With a tag such as v1.2.3, also check that the tag is "v" and
# that version, and stop with an error when it is not (COLLIERY-I-0712).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$root/Cargo.toml")
if [ -z "$version" ]; then
    echo "error: no version in [workspace.package] of Cargo.toml" >&2
    exit 1
fi

if [ $# -gt 0 ]; then
    tag=$1
    if [ "$tag" != "v$version" ]; then
        echo "error: the tag $tag does not match the version $version in Cargo.toml; expected v$version" >&2
        exit 1
    fi
fi
echo "$version"
