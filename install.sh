#!/bin/sh
# Install the gna binary from a GitHub release (COLLIERY-I-0712).
#
#   curl -fsSL https://raw.githubusercontent.com/colliery-io/gna/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/colliery-io/gna/main/install.sh | sh -s -- --version 0.1.0 --dir ~/bin
#
# Options (or environment variables):
#   --version X   (GNA_VERSION)      the release to install. Default: the latest.
#   --dir PATH    (GNA_INSTALL_DIR)  the folder for gna. Default: ~/.local/bin.
# GNA_RELEASES_URL changes where releases come from (for tests and mirrors).
set -eu

releases=${GNA_RELEASES_URL:-https://github.com/colliery-io/gna/releases}
version=${GNA_VERSION:-}
dir=${GNA_INSTALL_DIR:-$HOME/.local/bin}

fail() {
    echo "gna install: error: $*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case $1 in
        --version)
            [ $# -ge 2 ] || fail "--version needs a value"
            version=$2
            shift 2
            ;;
        --dir)
            [ $# -ge 2 ] || fail "--dir needs a value"
            dir=$2
            shift 2
            ;;
        -h | --help)
            echo "usage: install.sh [--version X] [--dir PATH]"
            echo "  --version X  the release to install (GNA_VERSION). Default: the latest."
            echo "  --dir PATH   the folder for gna (GNA_INSTALL_DIR). Default: ~/.local/bin."
            exit 0
            ;;
        *) fail "unknown option: $1" ;;
    esac
done

command -v curl > /dev/null 2>&1 || fail "curl is needed"
command -v tar > /dev/null 2>&1 || fail "tar is needed"

# The target of this machine.
os=$(uname -s)
arch=$(uname -m)
case $arch in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "no gna binary for the architecture $arch (x86_64 and arm64 only)" ;;
esac
case $os in
    Darwin)
        # A shell under Rosetta says x86_64 on Apple silicon: use the arm64 binary.
        if [ "$arch" = x86_64 ] && [ "$(sysctl -n hw.optional.arm64 2> /dev/null || true)" = 1 ]; then
            arch=aarch64
        fi
        target=$arch-apple-darwin
        ;;
    Linux) target=$arch-unknown-linux-musl ;;
    *) fail "no gna binary for the OS $os (macOS and Linux only)" ;;
esac

# The latest release: GitHub redirects releases/latest to releases/tag/v<version>.
if [ -z "$version" ]; then
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$releases/latest") ||
        fail "cannot find the latest release at $releases/latest"
    version=${url##*/tag/v}
    [ "$version" != "$url" ] || fail "cannot find the latest release at $releases/latest"
fi
version=${version#v}

file=gna-$version-$target.tar.gz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "gna install: downloading gna $version for $target"
curl -fsSL -o "$tmp/$file" "$releases/download/v$version/$file" ||
    fail "cannot download $releases/download/v$version/$file"
curl -fsSL -o "$tmp/SHA256SUMS" "$releases/download/v$version/SHA256SUMS" ||
    fail "cannot download $releases/download/v$version/SHA256SUMS"

# Check the tarball against SHA256SUMS.
expected=$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
[ -n "$expected" ] || fail "$file is not in SHA256SUMS"
if command -v sha256sum > /dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$file" | awk '{ print $1 }')
elif command -v shasum > /dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/$file" | awk '{ print $1 }')
else
    fail "sha256sum or shasum is needed"
fi
[ "$actual" = "$expected" ] || fail "the checksum of $file does not match SHA256SUMS"

mkdir -p "$tmp/x" "$dir"
tar -xzf "$tmp/$file" -C "$tmp/x" gna
cp "$tmp/x/gna" "$dir/gna.new"
chmod 755 "$dir/gna.new"
mv -f "$dir/gna.new" "$dir/gna"
echo "gna install: installed $dir/gna ($("$dir/gna" --version))"

case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "gna install: $dir is not on your PATH. Add it, for example: export PATH=\"$dir:\$PATH\"" ;;
esac
