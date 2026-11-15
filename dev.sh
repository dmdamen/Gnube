#!/usr/bin/env bash
# Development helper. Rust, GTK, GStreamer, yt-dlp and every other tool run in
# a podman container, so nothing needs installing on this machine.
#
#   ./dev.sh image        build the development image (localhost/gnube-dev)
#   ./dev.sh test         fmt + clippy + all tests with the 95% coverage gate
#                         (HTML report in target/llvm-cov/html)
#   ./dev.sh quick [args] cargo test without coverage, for fast red/green loops
#   ./dev.sh run          start Gnube on this Wayland session; downloads land in
#                         ~/Videos/Gnube, app data in ~/.cache/gnube-dev/home
#   ./dev.sh screenshots  run Gnube against the real YouTube in a headless
#                         compositor; saves target/screenshots/*.png (--dark)
#   ./dev.sh update-ytdlp refresh yt-dlp in the image (YouTube changes often)
#   ./dev.sh cargo ...    any cargo command inside the container
#   ./dev.sh shell        interactive shell in the container
set -euo pipefail
cd "$(dirname "$0")"

IMAGE=${IMAGE:-localhost/gnube-dev}
COVERAGE_MIN=${COVERAGE_MIN:-95}
IGNORE='crates/gnube/src/main.rs'

# in_container [podman options --] command...
in_container() {
  local opts=()
  while [[ $# -gt 0 && $1 != -- ]]; do opts+=("$1"); shift; done
  [[ ${1:-} == -- ]] && shift
  podman image exists "$IMAGE" || podman build -t "$IMAGE" -f container/Containerfile container
  podman run --rm --userns=keep-id --security-opt label=disable \
    -v "$PWD":/src -v gnube-cargo:/cargo -w /src \
    -e CARGO_TERM_COLOR=always "${opts[@]}" "$IMAGE" "$@"
}

# Commands run with a headless Wayland compositor, for the GTK tests.
HEADLESS='
  export XDG_RUNTIME_DIR=$(mktemp -d) WAYLAND_DISPLAY=wayland-test GDK_BACKEND=wayland
  export XDG_CACHE_HOME=/tmp/cache
  export GSETTINGS_BACKEND=memory GTK_A11Y=none NO_AT_BRIDGE=1 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1
  weston --backend=headless --socket=wayland-test --idle-time=0 >/tmp/weston.log 2>&1 &
  for _ in $(seq 50); do [[ -S $XDG_RUNTIME_DIR/wayland-test ]] && break; sleep 0.1; done
'

case ${1:-} in
  image)
    podman build -t "$IMAGE" -f container/Containerfile container
    ;;
  update-ytdlp)
    podman build --no-cache -t "$IMAGE" -f container/Containerfile container
    ;;
  test)
    in_container -- bash -euc "$HEADLESS
      cargo fmt --all --check
      cargo clippy --workspace --all-targets -- -D warnings
      cargo llvm-cov --workspace --html --ignore-filename-regex '$IGNORE'
      cargo llvm-cov report --summary-only --ignore-filename-regex '$IGNORE' \
        --fail-under-lines $COVERAGE_MIN"
    ;;
  quick)
    shift
    in_container -- bash -euc "$HEADLESS cargo test --workspace \"\$@\"" bash "$@"
    ;;
  screenshots)
    shift
    in_container -- bash -euc "$HEADLESS cargo run -q -p gnube --example screenshots -- \"\$@\"" bash "$@"
    ;;
  cargo)
    shift
    in_container -- cargo "$@"
    ;;
  shell)
    in_container -it -- bash
    ;;
  run)
    home=$HOME/.cache/gnube-dev/home
    videos=$HOME/Videos/Gnube
    mkdir -p "$home" "$videos"
    sockets=(-v "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY":/tmp/xdg/"$WAYLAND_DISPLAY")
    [[ -S $XDG_RUNTIME_DIR/pulse/native ]] && sockets+=(-v "$XDG_RUNTIME_DIR/pulse/native":/tmp/xdg/pulse/native)
    [[ -S $XDG_RUNTIME_DIR/pipewire-0 ]] && sockets+=(-v "$XDG_RUNTIME_DIR/pipewire-0":/tmp/xdg/pipewire-0)
    [[ -e /dev/dri ]] && sockets+=(--device /dev/dri)
    # The session bus lets "Show in Folder" ask the file manager to open a
    # folder; downloads keep their real path so the file manager finds them.
    [[ -S $XDG_RUNTIME_DIR/bus ]] && sockets+=(-v "$XDG_RUNTIME_DIR/bus":/tmp/xdg/bus
      -e DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/xdg/bus)
    mkdir -p "$home/.config"
    echo "XDG_VIDEOS_DIR=\"$(dirname "$videos")\"" >"$home/.config/user-dirs.dirs"
    in_container -it "${sockets[@]}" \
      -v "$home":/home/dev -e HOME=/home/dev -v "$videos":"$videos" \
      -e XDG_RUNTIME_DIR=/tmp/xdg -e WAYLAND_DISPLAY="$WAYLAND_DISPLAY" -e GDK_BACKEND=wayland \
      -e PULSE_SERVER=unix:/tmp/xdg/pulse/native -e GSETTINGS_BACKEND=keyfile \
      -- cargo run --release -p gnube
    ;;
  *)
    sed -n '2,15p' "$0"
    exit 1
    ;;
esac
