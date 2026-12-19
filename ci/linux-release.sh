#!/bin/sh
# Builds the static Linux archives into dist/: cdl-<target>.tar.gz for each target, and SHA256SUMS.
# The GitLab pipeline and the GitHub mirror both run it in the cargo-zigbuild image.
# Usage: ci/linux-release.sh [<tag>]. A tag vX.Y.Z must match the version of Cargo.toml and of
# templates/cdl.gitlab-ci.yml.
set -eu

targets="x86_64-unknown-linux-musl aarch64-unknown-linux-musl"
tag="${1:-}"

fail() {
    echo "$1" >&2
    exit 1
}

version="$(cargo pkgid -p cdl | sed 's/.*[#@]//')"
case "$tag" in
    v[0-9]*) [ "$tag" = "v$version" ] || fail "The tag $tag does not match the version $version in Cargo.toml." ;;
esac
grep -Fqx "    CDL_VERSION: \"$version\"" templates/cdl.gitlab-ci.yml \
    || fail "templates/cdl.gitlab-ci.yml does not install version $version."

rustup target add $targets
target_args=""
for target in $targets; do
    target_args="$target_args --target $target"
done
cargo zigbuild --locked --release -p cdl $target_args

# The build machine is amd64, so the x86_64 binary must start here.
target/x86_64-unknown-linux-musl/release/cdl --version | grep -Fx "cdl $version" > /dev/null \
    || fail "The x86_64 binary does not report version $version."

rm -rf dist
mkdir dist
for target in $targets; do
    binary="target/$target/release/cdl"
    file "$binary" | grep -Eq 'statically linked|static-pie linked' || fail "$binary is not static."
    staging="$(mktemp -d)"
    cp "$binary" README.md LICENSE THIRD-PARTY-NOTICES.txt "$staging/"
    tar -czf "dist/cdl-$target.tar.gz" --owner=0 --group=0 --mode=u=rwX,go=rX \
        -C "$staging" cdl README.md LICENSE THIRD-PARTY-NOTICES.txt
    rm -rf "$staging"
done
(cd dist && sha256sum cdl-*.tar.gz > SHA256SUMS && cat SHA256SUMS)
