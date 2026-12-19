#!/bin/sh
# Renders the terminal recordings of the README: docs/demo/<name>.gif.
#
# Usage: sh docs/demo/render.sh [<name> ...]
# Without a name, it renders every recording. It needs Docker and nothing else.
#
# The script runs in three places:
#   - On the host, it starts the two containers below.
#   - "build" runs in the cargo-zigbuild image. It builds the static Linux cdl and the demo
#     gateway (crates/cdl/examples/demo_server) from a read-only mount of the repository.
#   - "record" runs in the VHS image. For each tape, it starts a fresh demo gateway on the
#     loopback address and renders the tape. No recording reaches a real environment.
# The host sets CDL_DEMO_CONTAINER=1 in both containers. Without it, "build" and "record" stop.
# The toolchain, the crate cache, the build output and the two binaries stay in the Docker volume
# cdl-demo-cache, so the target folder of the host stays as it is.
set -eu

ZIGBUILD_IMAGE="ghcr.io/rust-cross/cargo-zigbuild:0.24.0@sha256:eb5578cfc06e070a09deb7b5852474bd128a4e561f9f123261b5ed2405e478b1"
VHS_IMAGE="ghcr.io/charmbracelet/vhs:v0.12.1@sha256:ea49a6a1c529be83153e88321892b5585964418f0b9055e8c1e0d732194234a3"
CACHE_VOLUME="cdl-demo-cache"
# Both containers run as amd64, also on an arm64 host, so the build target fits the VHS image.
PLATFORM="linux/amd64"
TARGET="x86_64-unknown-linux-musl"
RECORDINGS="quickstart publish post pipeline help"
# The tapes use these: settings.tape points CDL_API_URL at the address, and each tape works in
# the project folder.
ADDRESS="127.0.0.1:8787"
PROJECT="/tmp/lantern-keep"
SERVER_LOG="/tmp/demo-server.log"
# The demo gateway starts the log line of each refused request with this text (UNSERVED in
# crates/cdl/examples/demo_server/gateway.rs).
UNSERVED="demo_server: unserved"

fail() {
    echo "render.sh: $1" >&2
    exit 1
}

fail_with_log() {
    echo "render.sh: $1. The log of the demo server follows." >&2
    cat "$SERVER_LOG" >&2 || true
    exit 1
}

in_container() {
    [ "${CDL_DEMO_CONTAINER:-}" = 1 ] || fail "\"$1\" runs only in the container that the host starts"
}

on_host() {
    command -v docker > /dev/null || fail "Docker is required"
    for name in "$@"; do
        [ -f "docs/demo/$name.tape" ] || fail "docs/demo/$name.tape does not exist"
    done
    # Git Bash: give Docker the Windows form of the path, and keep /work and /cache unchanged.
    root="$(pwd -W 2>/dev/null || pwd)"
    export MSYS_NO_PATHCONV=1
    docker run --rm --init --platform "$PLATFORM" -e CDL_DEMO_CONTAINER=1 \
        -v "$root:/work:ro" -v "$CACHE_VOLUME:/cache" -w /work \
        "$ZIGBUILD_IMAGE" sh docs/demo/render.sh build
    # On a Linux host, the files that root writes in the container must belong to the user.
    # Rootless Docker already maps root in the container to the user, so a chown would be wrong.
    owner=""
    if [ "$(uname -s)" = Linux ] && ! docker info --format '{{.SecurityOptions}}' | grep -q rootless; then
        owner="-e HOST_OWNER=$(id -u):$(id -g)"
    fi
    # shellcheck disable=SC2086 # $owner is empty or two words on purpose.
    docker run --rm --init --platform "$PLATFORM" -e CDL_DEMO_CONTAINER=1 \
        -v "$root:/work" -v "$CACHE_VOLUME:/cache:ro" -w /work $owner \
        --entrypoint sh "$VHS_IMAGE" docs/demo/render.sh record "$@"
}

build() {
    export CARGO_HOME=/cache/cargo RUSTUP_HOME=/cache/rustup CARGO_TARGET_DIR=/cache/target
    export ZIG_GLOBAL_CACHE_DIR=/cache/zig
    # rust-toolchain.toml names the toolchain; the image carries another one.
    rustup show active-toolchain > /dev/null 2>&1 || rustup toolchain install
    rustup target add "$TARGET"
    release="$CARGO_TARGET_DIR/$TARGET/release"
    mkdir -p /cache/bin
    # Two cargo runs: in one run, the features of the example's dev-dependencies (wiremock) would
    # also apply to the dependencies of cdl, and the recordings would show another binary.
    cargo zigbuild --locked --release -p cdl --bin cdl --target "$TARGET"
    cp "$release/cdl" /cache/bin/
    cargo zigbuild --locked --release -p cdl --example demo_server --target "$TARGET"
    cp "$release/examples/demo_server" /cache/bin/
}

record() {
    export PATH="/cache/bin:$PATH"
    for name in "$@"; do
        echo "Recording $name" >&2
        rm -rf "$PROJECT" /tmp/cdl-config
        rm -f "$SERVER_LOG"
        mkdir -p "$PROJECT"
        cp docs/demo/project/CHANGELOG.md docs/demo/project/notes.md docs/demo/project/crypt.png \
            "$PROJECT/"
        demo_server "$ADDRESS" "$PROJECT/build" > "$SERVER_LOG" 2>&1 &
        server=$!
        wait_for_server "$server"
        vhs "docs/demo/$name.tape" || fail_with_log "VHS failed on docs/demo/$name.tape"
        # A server that crashed during the tape makes kill fail or wait report another status.
        kill "$server" 2> /dev/null || fail_with_log "the demo server stopped during $name.tape"
        status=0
        # The redirection keeps the "Terminated" job message of dash out of the log.
        wait "$server" 2> /dev/null || status=$?
        # 143 is the exit status after SIGTERM.
        [ "$status" -eq 143 ] || fail_with_log "the demo server ended with status $status"
        if grep -qs "^$UNSERVED" "$SERVER_LOG"; then
            fail_with_log "the demo server refused a request, so docs/demo/$name.gif shows an error"
        fi
        if [ -n "${HOST_OWNER:-}" ]; then
            chown "$HOST_OWNER" "docs/demo/$name.gif"
        fi
    done
}

wait_for_server() {
    tries=0
    until grep -qs "listens on" "$SERVER_LOG"; do
        kill -0 "$1" 2> /dev/null || fail_with_log "the demo server did not start"
        tries=$((tries + 1))
        [ "$tries" -le 600 ] || fail_with_log "the demo server did not start within 60 seconds"
        sleep 0.1
    done
}

case "${1:-}" in
    build)
        in_container build
        build
        ;;
    record)
        in_container record
        shift
        record "$@"
        ;;
    *)
        cd "$(dirname "$0")/../.."
        if [ "$#" -eq 0 ]; then
            # shellcheck disable=SC2086 # The list splits into names on purpose.
            set -- $RECORDINGS
        fi
        on_host "$@"
        ;;
esac
