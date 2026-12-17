#!/bin/sh
# Redix installer for Linux, macOS, and Windows (through WSL).
#
#   curl -fsSL https://raw.githubusercontent.com/DrHazemAli/redix/main/install.sh | sh
#
# Builds rr-node from source and installs it. Environment overrides:
#   REDIX_PREFIX  install directory      (default: $HOME/.local/bin)
#   REDIX_REF     branch or tag to build (default: main)
#   REDIX_REPO    git URL                (default: https://github.com/DrHazemAli/redix.git)
#   REDIX_YES=1   install missing system packages without asking
set -eu

REPO=${REDIX_REPO:-https://github.com/DrHazemAli/redix.git}
REF=${REDIX_REF:-main}
PREFIX=${REDIX_PREFIX:-$HOME/.local/bin}
MIN_RUST=1.88

say()  { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

confirm() {
  [ "${REDIX_YES:-0}" = 1 ] && return 0
  [ -r /dev/tty ] || return 1
  printf '%s [y/N] ' "$1" >/dev/tty
  read -r answer </dev/tty || return 1
  case $answer in y|Y|yes|YES) return 0 ;; *) return 1 ;; esac
}

sudo_cmd() {
  if [ "$(id -u)" = 0 ]; then "$@"
  elif have sudo; then sudo "$@"
  else die "need root to run: $*"
  fi
}

# 1. Platform
os=$(uname -s)
case $os in
  Linux)  platform=linux ;;
  Darwin) platform=macos ;;
  MINGW*|MSYS*|CYGWIN*)
    die "native Windows shells are not supported. Run install.ps1 from PowerShell, or run this script inside WSL." ;;
  *) die "unsupported system: $os" ;;
esac
grep -qi microsoft /proc/version 2>/dev/null && platform=wsl
say "Installing Redix on $platform ($(uname -m))"

# 2. System packages: a C compiler and git
install_system_packages() {
  if have apt-get; then sudo_cmd apt-get update -qq && sudo_cmd apt-get install -y -qq build-essential git curl ca-certificates
  elif have dnf; then sudo_cmd dnf install -y gcc make git curl
  elif have yum; then sudo_cmd yum install -y gcc make git curl
  elif have pacman; then sudo_cmd pacman -Sy --noconfirm --needed base-devel git curl
  elif have zypper; then sudo_cmd zypper install -y gcc make git curl
  elif have apk; then sudo_cmd apk add --no-cache build-base git curl
  else die "install a C compiler and git, then run this script again"
  fi
}

if ! have cc || ! have git; then
  if [ "$platform" = macos ]; then
    xcode-select --install 2>/dev/null || true
    die "install the Xcode Command Line Tools (a window should have opened), then run this script again"
  fi
  confirm "A C compiler and git are required. Install them with the system package manager?" \
    || die "install a C compiler and git, then run this script again"
  install_system_packages
fi

# 3. Rust toolchain
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

version_ge() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -t. -k1,1n -k2,2n | head -n1)" = "$2" ]; }

rust_ok() {
  have cargo && have rustc || return 1
  current=$(rustc --version | awk '{print $2}' | cut -d. -f1,2)
  version_ge "$current" "$MIN_RUST"
}

if ! rust_ok; then
  if have rustup; then
    say "Updating Rust to stable"
    rustup update stable --no-self-update >/dev/null
    rustup default stable >/dev/null
  else
    say "Installing Rust (rustup, minimal profile)"
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
    . "$HOME/.cargo/env"
  fi
  rust_ok || die "Rust $MIN_RUST or newer is required"
fi
say "Using $(rustc --version)"

# 4. Source: the current checkout if we are in one, otherwise a fresh clone
if [ -f Cargo.toml ] && [ -d crates/node ] && grep -q '^members = \["crates/\*"\]' Cargo.toml; then
  src=$(pwd)
  say "Building from this checkout: $src"
else
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT INT TERM
  say "Fetching $REPO ($REF)"
  git clone --quiet --depth 1 --branch "$REF" "$REPO" "$tmp/redix"
  src=$tmp/redix
fi

# 5. Build and install
say "Building rr-node (release). The first build takes a few minutes."
(cd "$src" && cargo build --release --locked --bin rr-node)

mkdir -p "$PREFIX"
install -m 0755 "$src/target/release/rr-node" "$PREFIX/rr-node"
say "Installed $(printf '%s' "$PREFIX/rr-node" | sed "s|^$HOME|~|")"

case ":$PATH:" in
  *":$PREFIX:"*) ;;
  *) warn "$PREFIX is not on your PATH. Add this line to your shell profile:"
     printf '    export PATH="%s:$PATH"\n' "$PREFIX" ;;
esac

have redis-cli || warn "redis-cli was not found. Any Redis client works; on Ubuntu: sudo apt-get install redis-tools, on macOS: brew install redis"

mkdir -p "$HOME/.redix" && chmod 700 "$HOME/.redix"

cat <<EOF

  Start a durable server:   rr-node --journal ~/.redix/data.rrj
  Talk to it:               redis-cli -p 6380 PING
  Guides:                   https://github.com/DrHazemAli/redix/tree/main/docs

EOF
