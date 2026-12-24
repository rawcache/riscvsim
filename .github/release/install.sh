#!/bin/sh
# riscvsim installer, attached to each GitHub release.
#
#   curl -fsSL <release>/install.sh | sh
#
# Detects your OS and CPU, downloads the matching archive from the same
# release, checks its SHA-256 checksum, and installs riscvsim into a bin
# folder in your home (override with RISCVSIM_INSTALL_DIR).
#
# The release workflow fills in the repository name below; this template is
# never run as-is.
set -eu

REPO="__RISCVSIM_REPO__"
TAG="__RISCVSIM_TAG__"
INSTALL_DIR="${RISCVSIM_INSTALL_DIR:-$HOME/.local/bin}"
# RISCVSIM_RELEASE_URL points at another copy of the release (used by tests).
BASE_URL="${RISCVSIM_RELEASE_URL:-https://github.com/$REPO/releases/download/$TAG}"

# ---------------------------------------------------------------------------
# output: color, the logo and a spinner in a real terminal; the same words and
# nothing else in pipes, logs, CI, with NO_COLOR and in dumb terminals.
# ---------------------------------------------------------------------------
FANCY=""
GREEN=""; RED=""; BOLD=""; DIM=""; END=""; ESC=""
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ -z "${CI:-}" ] && [ "${TERM:-dumb}" != "dumb" ]; then
  FANCY=1
  ESC=$(printf '\033')
  GREEN="${ESC}[32m"; RED="${ESC}[31m"; BOLD="${ESC}[1m"; DIM="${ESC}[2m"; END="${ESC}[0m"
fi

tmp=$(mktemp -d)
STEP_LOG="$tmp/step.log"
cleanup() {
  [ -z "$FANCY" ] || printf '%s' "${ESC}[?25h"  # always bring the cursor back
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

say()  { printf '  %s\n' "$1"; }
ok()   { say "${GREEN}✓${END} $1"; }
fail() {
  say "${RED}✗${END} $1" >&2
  if [ -s "$STEP_LOG" ]; then
    tail -4 "$STEP_LOG" | sed 's/^/    /' >&2
  fi
  exit 1
}

# True when the terminal has the 256 colors the logo needs.
many_colors() {
  [ -n "$FANCY" ] || return 1
  case "${COLORTERM:-}" in truecolor|24bit) return 0 ;; esac
  case "$TERM" in *256color*) return 0 ;; esac
  [ "$(tput colors 2>/dev/null || echo 0)" -ge 256 ]
}

# bar COLOR BEFORE WIDTH AFTER TEXT: one row of the logo, drawn with spaces,
# and the text beside it.
bar() {
  printf '  %*s%s%*s%s%*s%s\n' "$2" '' "${ESC}[48;5;$1m" "$3" '' "$END" "$4" '' "$5"
}

title() {
  name="${BOLD}riscvsim${END}"
  tagline="${DIM}Watch a processor run your code${END}"
  printf '\n'
  if many_colors; then
    # The same shape and colors as cli/src/tui/logo.rs and theme.rs.
    bar 231 1 5 0 ''
    bar 254 0 7 5 "$name"
    bar 249 1 6 5 "$tagline"
    bar 78 3 3 0 ''
  else
    say "$name"
    say "$tagline"
  fi
  printf '\n'
}

# run_step "Doing it" "Did it" command args...
# In a terminal a spinner turns while the command runs. The line then settles
# to a green check, or is cleared so the caller can say what went wrong.
run_step() {
  doing="$1"; did="$2"; shift 2
  : > "$STEP_LOG"
  if [ -z "$FANCY" ]; then
    "$@" >"$STEP_LOG" 2>&1 || return 1
    ok "$did"
    return 0
  fi
  "$@" >"$STEP_LOG" 2>&1 &
  step_pid=$!
  printf '%s' "${ESC}[?25l"
  while kill -0 "$step_pid" 2>/dev/null; do
    for frame in '⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏'; do
      kill -0 "$step_pid" 2>/dev/null || break
      printf '\r  %s %s' "$frame" "$doing"
      sleep 0.08
    done
  done
  step_code=0
  wait "$step_pid" || step_code=1
  printf '\r%s' "${ESC}[K${ESC}[?25h"
  [ "$step_code" -eq 0 ] || return 1
  ok "$did"
}

# A friendly way to show paths inside your home folder.
# shellcheck disable=SC2088  # the tilde is for display only
pretty() {
  case "$1" in
    "$HOME"/*) printf '~/%s' "${1#"$HOME"/}" ;;
    *) printf '%s' "$1" ;;
  esac
}

# The one command that puts the install folder on the PATH of your shell.
path_command() {
  case "$INSTALL_DIR" in
    "$HOME"/*) folder="\$HOME/${INSTALL_DIR#"$HOME"/}" ;;
    *) folder="$INSTALL_DIR" ;;
  esac
  add="export PATH=\"$folder:\$PATH\""
  case "${SHELL:-}" in
    */zsh) profile="$HOME/.zshrc" ;;
    */bash) if [ "$os" = macos ]; then profile="$HOME/.bash_profile"; else profile="$HOME/.bashrc"; fi ;;
    */fish) printf 'fish_add_path "%s"' "$folder"; return ;;
    *) printf '%s' "$add"; return ;;
  esac
  profile=$(pretty "$profile")
  printf "echo '%s' >> %s && source %s" "$add" "$profile" "$profile"
}

title

# One copy is enough: two of them hide each other. Homebrew keeps its own up
# to date. Setting RISCVSIM_INSTALL_DIR installs a second copy anyway.
if [ -z "${RISCVSIM_INSTALL_DIR:-}" ] && command -v brew >/dev/null 2>&1 &&
  brew list --versions riscvsim >/dev/null 2>&1; then
  say "You already have riscvsim from Homebrew. To update it, run:"
  printf '\n'
  say "  brew upgrade riscvsim"
  printf '\n'
  exit 0
fi

case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) fail "this installer supports macOS and Linux. Elsewhere: cargo install --path cli" ;;
esac
case "$(uname -m)" in
  arm64|aarch64) cpu=arm64 ;;
  x86_64|amd64) cpu=x86_64 ;;
  *) fail "there is no prebuilt riscvsim for this CPU ($(uname -m)). Build it: cargo install --path cli" ;;
esac
asset="riscvsim-$os-$cpu.tar.gz"
case "$os-$cpu" in
  macos-arm64) system="macOS, Apple silicon" ;;
  macos-*) system="macOS, Intel" ;;
  *) system="Linux, $cpu" ;;
esac
ok "Found your system: $system"

command -v curl >/dev/null 2>&1 || fail "curl is needed to download riscvsim; install it and run this again"
run_step "Downloading riscvsim" "Downloaded riscvsim" curl -fsSL "$BASE_URL/$asset" -o "$tmp/$asset" ||
  fail "could not download $asset. Check your connection and try again"
curl -fsSL "$BASE_URL/SHA256SUMS" -o "$tmp/SHA256SUMS" ||
  fail "could not download the checksum file. Check your connection and try again"

expected=$(grep " $asset\$" "$tmp/SHA256SUMS" | cut -d' ' -f1)
[ -n "$expected" ] || fail "the checksum file has no entry for $asset; please report this"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$tmp/$asset" | cut -d' ' -f1)
else
  actual=$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1)
fi
[ "$expected" = "$actual" ] || fail "the download does not match its checksum, so it was not installed. Try again"
ok "Checksum verified"

{
  tar -xzf "$tmp/$asset" -C "$tmp" &&
    mkdir -p "$INSTALL_DIR" &&
    mv "$tmp/riscvsim" "$INSTALL_DIR/riscvsim" &&
    chmod +x "$INSTALL_DIR/riscvsim"
} >"$STEP_LOG" 2>&1 || fail "could not unpack the download; please report this"
version=$("$INSTALL_DIR/riscvsim" --version 2>"$STEP_LOG") ||
  fail "the installed riscvsim did not start; please report this"
version=$(printf '%s\n' "$version" | head -1 | cut -d' ' -f2)
ok "${BOLD}riscvsim${END} $version installed in $(pretty "$INSTALL_DIR")"
printf '\n'

case ":$PATH:" in
  *":$INSTALL_DIR:"*)
    say "You are ready. Start with:"
    ;;
  *)
    say "One last step, so your terminal can find it. Paste this:"
    printf '\n'
    say "  $(path_command)"
    printf '\n'
    say "Then start with:"
    ;;
esac
printf '\n'
say "  ${BOLD}riscvsim${END}"
printf '\n'
