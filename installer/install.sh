#!/bin/sh
# ── Hiveflow CLI — one-line installer (macOS + Linux) ─────────
#   curl -fsSL https://hiveflow.ai/install.sh | sh
#
# Installs the native hiveflow binary from the GitHub releases:
#   1. detects the platform (Darwin arm64/x86_64, Linux aarch64/x86_64)
#   2. downloads hiveflow-<target>.tar.gz + SHA256SUMS and verifies the sha256
#   3. installs the binary to ~/.local/bin/hiveflow (+ hive, hf, flow symlinks)
# If there is no binary for this platform or the download fails, it falls back to
# the previous install (the bash CLI from the npm package in ~/.hiveflow/cli).
# A checksum mismatch never falls back: it stops without touching anything.
#
# Overrides:
#   HIVEFLOW_VERSION=x.y.z       a specific release instead of the latest
#   HIVEFLOW_INSTALL_DIR=<dir>   where the binary goes (default ~/.local/bin)
#   HIVEFLOW_RELEASES_BASE=<url> releases base (default https://github.com/hiveflowai/hiveflow-cli/releases)
#   HIVEFLOW_NPM_REGISTRY=<url>  npm package URL for the fallback (default https://registry.npmjs.org/@hiveflow/cli)
#
# POSIX sh (no bash, no jq): works with dash, ash/busybox and macOS /bin/sh.
set -eu

RELEASES_BASE="${HIVEFLOW_RELEASES_BASE:-https://github.com/hiveflowai/hiveflow-cli/releases}"
RELEASES_BASE="${RELEASES_BASE%/}"
BIN_DIR="${HIVEFLOW_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${HIVEFLOW_VERSION:-}"
VERSION="${VERSION#v}"
REGISTRY="${HIVEFLOW_NPM_REGISTRY:-https://registry.npmjs.org/@hiveflow/cli}"
REGISTRY="${REGISTRY%/}"
LEGACY_DIR="$HOME/.hiveflow/cli"

say()  { printf '  %s\n' "$*"; }
warn() { printf '  ! %s\n' "$*" >&2; }
fail() { printf '  ✗ %s\n' "$*" >&2; exit 1; }

TMP="$(mktemp -d 2>/dev/null || mktemp -d -t hiveflow)"
trap 'rm -rf "$TMP"' EXIT
trap 'exit 130' INT TERM

# download <url> <file>
download() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 2 "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    fail "curl or wget is required. Install one and retry."
  fi
}

# sha256 <file> → hex digest
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  else
    return 1
  fi
}

# Rust target triple for this machine, or empty if there is no binary for it.
detect_target() {
  os="$(uname -s 2>/dev/null || echo unknown)"
  arch="$(uname -m 2>/dev/null || echo unknown)"
  case "$os" in
    Darwin)
      # A shell under Rosetta reports x86_64 on Apple silicon: prefer the native binary.
      if [ "$arch" = x86_64 ]; then
        if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ] \
          || [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
          arch=arm64
        fi
      fi
      case "$arch" in
        arm64|aarch64) echo aarch64-apple-darwin ;;
        x86_64)        echo x86_64-apple-darwin ;;
      esac ;;
    Linux)
      case "$arch" in
        aarch64|arm64) echo aarch64-unknown-linux-musl ;;
        x86_64|amd64)  echo x86_64-unknown-linux-musl ;;
      esac ;;
  esac
}

# A shortcut this installer may replace: a symlink to our binary or to an old bash
# install (~/.hiveflow/cli or a global npm install of @hiveflow/cli). Never runs it.
is_ours() {
  [ -L "$1" ] || return 1
  case "$(readlink "$1" 2>/dev/null || true)" in
    hiveflow|./hiveflow|"$BIN_DIR/hiveflow"|*/.hiveflow/cli/*|*/@hiveflow/cli/*) return 0 ;;
  esac
  return 1
}

# Native binary install. Returns 1 (→ fallback) if the release cannot be used;
# exits on a checksum mismatch.
install_binary() {
  target="$1"
  asset="hiveflow-$target.tar.gz"
  if [ -n "$VERSION" ]; then url="$RELEASES_BASE/download/v$VERSION"; else url="$RELEASES_BASE/latest/download"; fi

  say "Downloading $asset${VERSION:+ (v$VERSION)}..."
  download "$url/$asset" "$TMP/$asset" 2>/dev/null || { warn "Could not download $url/$asset"; return 1; }
  download "$url/SHA256SUMS" "$TMP/SHA256SUMS" 2>/dev/null || { warn "Could not download $url/SHA256SUMS"; return 1; }

  expected="$(awk -v a="$asset" '{ n = $2; sub(/^\*/, "", n); if (n == a) { print tolower($1); exit } }' "$TMP/SHA256SUMS")"
  [ -n "$expected" ] || { warn "SHA256SUMS has no entry for $asset"; return 1; }
  actual="$(sha256 "$TMP/$asset")" || fail "No sha256 tool found (sha256sum, shasum or openssl). Nothing was installed."
  if [ "$actual" != "$expected" ]; then
    fail "Checksum mismatch for $asset (expected $expected, got $actual). Nothing was installed."
  fi
  say "Checksum OK"

  mkdir -p "$TMP/x"
  tar -xzf "$TMP/$asset" -C "$TMP/x" || { warn "Could not unpack $asset"; return 1; }
  [ -f "$TMP/x/hiveflow" ] || { warn "$asset does not contain hiveflow"; return 1; }
  chmod 755 "$TMP/x/hiveflow"
  got="$("$TMP/x/hiveflow" --version </dev/null 2>/dev/null || true)"
  case "$got" in
    "hiveflow "*) : ;;
    *) warn "The downloaded binary does not run on this machine"; return 1 ;;
  esac

  mkdir -p "$BIN_DIR" || fail "Cannot create $BIN_DIR"
  # Old bash install: ~/.local/bin/hiveflow (and shortcuts) → ~/.hiveflow/cli/hiveflow.sh
  for n in hiveflow hive hf flow; do
    if [ -L "$BIN_DIR/$n" ]; then
      case "$(readlink "$BIN_DIR/$n" 2>/dev/null || true)" in
        */.hiveflow/cli/*) rm -f "$BIN_DIR/$n" ;;
      esac
    fi
  done
  # Same-directory copy + rename: atomic even if hiveflow is running.
  cp "$TMP/x/hiveflow" "$BIN_DIR/.hiveflow.new.$$" || fail "Cannot write to $BIN_DIR"
  chmod 755 "$BIN_DIR/.hiveflow.new.$$"
  mv -f "$BIN_DIR/.hiveflow.new.$$" "$BIN_DIR/hiveflow" || { rm -f "$BIN_DIR/.hiveflow.new.$$"; fail "Cannot write to $BIN_DIR/hiveflow"; }

  # Shortcuts: hive, hf, flow (hf is also the HuggingFace CLI: never overwrite another program)
  made=""
  for s in hive hf flow; do
    p="$BIN_DIR/$s"
    if [ -e "$p" ] || [ -L "$p" ]; then
      if is_ours "$p"; then ln -sf hiveflow "$p"; made="$made $s"; else warn "'$p' already exists and is not hiveflow — not overwriting"; fi
      continue
    fi
    other="$(command -v "$s" 2>/dev/null || true)"
    if [ -n "$other" ] && ! is_ours "$other"; then
      warn "'$s' already exists on your system ($other) — not creating the shortcut"
      continue
    fi
    ln -s hiveflow "$p"; made="$made $s"
  done

  say "✓ $("$BIN_DIR/hiveflow" --version </dev/null) installed in $BIN_DIR/hiveflow"
  [ -n "$made" ] && say "  shortcuts:$made"
  if [ -d "$LEGACY_DIR" ]; then
    say "  The previous bash install in $LEGACY_DIR is no longer used (you can remove it)."
  fi
  return 0
}

# Previous behavior (bash CLI from the npm package), used when there is no binary.
install_legacy() {
  command -v bash >/dev/null 2>&1 || fail "bash is required for the bash CLI fallback. Install it and retry."
  command -v tar >/dev/null 2>&1 || fail "tar is required. Install it and retry."
  say "Installing the bash CLI from npm instead..."
  meta="$TMP/meta.json"
  download "$REGISTRY/latest" "$meta" || fail "Could not reach the npm registry."
  v="$(sed -n 's/.*"version" *: *"\([^"]*\)".*/\1/p' "$meta" | head -1)"
  [ -n "$v" ] || fail "Could not resolve the latest version."
  say "Latest version: $v"
  download "$REGISTRY/-/cli-$v.tgz" "$TMP/cli.tgz" || fail "Download failed: $REGISTRY/-/cli-$v.tgz"
  tar -xzf "$TMP/cli.tgz" -C "$TMP"
  mkdir -p "$(dirname "$LEGACY_DIR")"
  rm -rf "$LEGACY_DIR"
  mv "$TMP/package" "$LEGACY_DIR"
  # The bundled installer does the rest: chmod, symlinks (hiveflow/hive/hf/flow in
  # ~/.local/bin), PATH hint and dependency check (jq, curl, AI CLIs)
  bash "$LEGACY_DIR/install.sh"
  echo ""
  say "✓ Hiveflow CLI $v installed in $LEGACY_DIR"
}

echo ""
say "🐝 Installing Hiveflow CLI..."
echo ""

TARGET="$(detect_target)"
if [ -z "$TARGET" ]; then
  warn "No native binary for $(uname -s) $(uname -m)."
  install_legacy
elif ! install_binary "$TARGET"; then
  warn "Native binary not available — falling back to the bash CLI."
  install_legacy
else
  first="$(command -v hiveflow 2>/dev/null || true)"
  if [ -n "$first" ] && [ "$first" != "$BIN_DIR/hiveflow" ]; then
    warn "Another hiveflow comes first in your PATH: $first"
    warn "(an old global npm install? remove it with: npm rm -g @hiveflow/cli)"
  fi
  case ":$PATH:" in
    *":$BIN_DIR:"*) : ;;
    *) warn "$BIN_DIR is not in your PATH. Add this to your shell profile (~/.zshrc, ~/.bashrc):"
       # shellcheck disable=SC2016
       printf '      export PATH="%s:$PATH"\n' "$BIN_DIR" ;;
  esac
fi

echo ""
say "Run:  hiveflow"
echo ""
