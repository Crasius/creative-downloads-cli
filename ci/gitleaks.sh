#!/bin/sh
# Scans for secrets with gitleaks and the rules of .gitleaks.toml:
# - the files of the commit, exported with checkout-index (which, unlike git archive, ignores
#   export-ignore), so caches and build output in the checkout stay out of the scan;
# - with a base commit as the argument, also every commit in <base>..HEAD, so a secret added and
#   removed again within a change is found too. An empty or all-zero base skips that part.
# Runs in the supply-chain jobs on Linux x64: it downloads one pinned release and checks its hash.
set -eu

version="8.30.1"
sha256="551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb"
archive="gitleaks_${version}_linux_x64.tar.gz"
base="${1:-}"

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
curl -fsSL -o "$dir/$archive" "https://github.com/gitleaks/gitleaks/releases/download/v$version/$archive"
echo "$sha256  $dir/$archive" | sha256sum -c -
tar -xzf "$dir/$archive" --no-same-owner -C "$dir" gitleaks
git checkout-index -a --prefix="$dir/tree/"
"$dir/gitleaks" dir --no-banner --redact --config .gitleaks.toml "$dir/tree"
case "$base" in
    "" | *[!0]*) ;;
    *) base="" ;;
esac
if [ -n "$base" ]; then
    "$dir/gitleaks" git --no-banner --redact --config .gitleaks.toml --log-opts="$base..HEAD" .
fi
