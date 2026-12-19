#!/usr/bin/env bash
# Development helper. Rust, GTK, GStreamer, yt-dlp and every other tool run in
# a podman container, so nothing needs installing on this machine.
#
#   ./dev.sh image        build the development image (localhost/gnube-dev)
#   ./dev.sh test         fmt + clippy + all tests with the 95% coverage gate
#                         (HTML report in target/llvm-cov/html)
#   ./dev.sh quick [args] cargo test without coverage, for fast red/green loops
#   ./dev.sh mutants [FILE...]  mutation-test the workspace (or just FILE...):
#                         every surviving mutant is code no test guards
#   ./dev.sh mutants --diff     the same, for the lines changed since HEAD
#   ./dev.sh check        test + mutants --diff (run before every commit)
#   ./dev.sh run          start Gnube on this Wayland session; downloads land in
#                         ~/Videos/Gnube, app data in ~/.cache/gnube-dev/home
#   ./dev.sh run-local    build in the container, run Gnube natively on this machine
#                         (needs yt-dlp on PATH; uses your real app data)
#   ./dev.sh screenshots  run Gnube against the real YouTube in a headless
#                         compositor; saves target/screenshots/*.png (--dark)
#   ./dev.sh update-ytdlp refresh yt-dlp in the image (YouTube changes often)
#   ./dev.sh install      build natively and install into ~/.local, with its
#                         launcher and icon in the app grid
#   ./dev.sh uninstall    remove what install put in ~/.local
#   ./dev.sh cargo ...    any cargo command inside the container
#   ./dev.sh shell        interactive shell in the container
set -euo pipefail
cd "$(dirname "$0")"

IMAGE=${IMAGE:-localhost/gnube-dev}
COVERAGE_MIN=${COVERAGE_MIN:-95}
IGNORE='crates/gnube/src/main.rs'
APP_ID=io.github.dmdamen.Gnube
BIN=$HOME/.local/bin/gnube
DESKTOP=$HOME/.local/share/applications/$APP_ID.desktop
ICON=$HOME/.local/share/icons/hicolor/scalable/apps/$APP_ID.svg

# in_container [podman options --] command...
in_container() {
  local opts=()
  while [[ $# -gt 0 && $1 != -- ]]; do opts+=("$1"); shift; done
  [[ ${1:-} == -- ]] && shift
  podman image exists "$IMAGE" || podman build -t "$IMAGE" -f container/Containerfile container
  # The memory cap stops a test that allocates without end (a mutant that
  # breaks a loop, say) from taking the whole machine down with it.
  podman run --rm --userns=keep-id --security-opt label=disable --memory 8g --memory-swap 8g \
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

test_gate() {
  in_container -- bash -euc "$HEADLESS
      desktop-file-validate data/$APP_ID.desktop
      cargo fmt --all --check
      cargo clippy --workspace --all-targets -- -D warnings
      cargo llvm-cov --workspace --html --ignore-filename-regex '$IGNORE'
      cargo llvm-cov report --summary-only --ignore-filename-regex '$IGNORE' \
        --fail-under-lines $COVERAGE_MIN"
}

# cargo-mutants breaks the code one small change at a time and fails if the
# tests still pass. Results land in target/mutants.out. A timeout is a planted
# bug that made a test hang: the tests did not pass, so it counts as caught
# (cargo-mutants exits 3 when timeouts were the only trouble).
mutants() {
  local args=()
  if [[ ${1:-} == --diff ]]; then
    mkdir -p target
    { git diff HEAD -- crates
      git ls-files --others --exclude-standard -- crates | while read -r f; do
        git diff --no-index /dev/null "$f" || true
      done; } > target/mutants.diff
    if [[ ! -s target/mutants.diff ]]; then
      echo "mutants: no changes under crates/ since HEAD"
      return
    fi
    args=(--in-diff target/mutants.diff)
  else
    for f in "$@"; do args+=(--file "$f"); done
  fi
  local status=0
  in_container -- bash -euc "$HEADLESS cargo mutants --workspace --output target --no-shuffle \"\$@\"" \
    bash "${args[@]}" || status=$?
  [[ $status == 3 ]] && return 0
  return "$status"
}

case ${1:-} in
  image)
    podman build -t "$IMAGE" -f container/Containerfile container
    ;;
  update-ytdlp)
    podman build --no-cache -t "$IMAGE" -f container/Containerfile container
    ;;
  test)
    test_gate
    ;;
  mutants)
    shift
    mutants "$@"
    ;;
  check)
    test_gate
    mutants --diff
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
  run-local)
    # Built in the container (Fedora 45 like this machine), run natively on the
    # host: real GPU, session bus, keyring and your own settings and data.
    shift
    in_container -- cargo build --release -p gnube
    exec target/release/gnube "$@"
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
  install)
    # A native build: the image is Fedora 45 like this machine, so the binary
    # uses the GTK, libadwaita and GStreamer that are already installed here.
    in_container -- cargo build --release -p gnube
    install -Dm755 target/release/gnube "$BIN"
    sed "s|^Exec=gnube$|Exec=$BIN|" data/$APP_ID.desktop | install -Dm644 /dev/stdin "$DESKTOP"
    install -Dm644 data/icons/$APP_ID.svg "$ICON"
    # GNOME Shell only rescans folders whose timestamp changed.
    touch "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor" "$(dirname "$ICON")"
    update-desktop-database "$HOME/.local/share/applications"
    echo "Installed $BIN (find \"Gnube\" in the app grid)"
    command -v yt-dlp >/dev/null || echo "Note: yt-dlp is not on PATH; Gnube needs it to search and play."
    ;;
  uninstall)
    rm -f "$BIN" "$DESKTOP" "$ICON"
    touch -c "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor"
    update-desktop-database "$HOME/.local/share/applications"
    echo "Removed Gnube from ~/.local"
    ;;
  *)
    sed -n '2,24p' "$0"
    exit 1
    ;;
esac
