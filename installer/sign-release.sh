#!/usr/bin/env bash
# Signs the binaries of a published CLI release and re-uploads them.
# Runs on the Mac mini, where the Developer ID certificate and the YubiKey live
# (the CI has neither, so rust-release.yml publishes unsigned binaries).
#
#   installer/sign-release.sh v2.0.1            # sign + upload
#   installer/sign-release.sh v2.0.1 --dry-run  # sign + verify, no upload
#
# - Windows (x64, arm64): Authenticode with the YubiKey, through the desktop
#   app's scripts/yubikey-sign.js (PIN from electron-builder.env).
# - macOS (arm64, x64): Developer ID + hardened runtime, notarized with notarytool
#   (Apple credentials from electron-builder.env).
# - Linux: unchanged (no code signing; the installer checks SHA256SUMS).
# Then regenerates SHA256SUMS and uploads everything with --clobber.
#
# Env: HIVEFLOW_DESKTOP_DIR (default ~/Code/hiveflow/hiveflow-desktop-app)
#      HIVEFLOW_SIGN_IDENTITY (default the Hiveflow, Inc. Developer ID)
set -euo pipefail

TAG="${1:?usage: sign-release.sh <tag> [--dry-run]}"
DRY="${2:-}"
REPO="hiveflowai/hiveflow-cli"
DESKTOP="${HIVEFLOW_DESKTOP_DIR:-$HOME/Code/hiveflow/hiveflow-desktop-app}"
IDENTITY="${HIVEFLOW_SIGN_IDENTITY:-Developer ID Application: Hiveflow, Inc. (VT8VZ5AJWT)}"
ENVFILE="$DESKTOP/electron-builder.env"
JAVA="$DESKTOP/build-tools/jdk/Contents/Home/bin/java"
JSIGN="$DESKTOP/build-tools/jsign.jar"
WIN_TARGETS="x86_64-pc-windows-msvc aarch64-pc-windows-msvc"
MAC_TARGETS="aarch64-apple-darwin x86_64-apple-darwin"

say() { printf '  %s\n' "$*"; }
fail() { printf '  ✗ %s\n' "$*" >&2; exit 1; }

[ "$(uname)" = Darwin ] || fail "Run this on the Mac mini (macOS)."
[ -f "$ENVFILE" ] || fail "Missing $ENVFILE"
[ -f "$DESKTOP/scripts/yubikey-sign.js" ] || fail "Missing $DESKTOP/scripts/yubikey-sign.js"
security find-identity -v -p codesigning | grep -q "$IDENTITY" || fail "Identity not in keychain: $IDENTITY"

W="$(mktemp -d -t hf-sign)"
trap 'rm -rf "$W"' EXIT
mkdir -p "$W/dl" "$W/out"

say "Downloading $TAG assets..."
gh release download "$TAG" -R "$REPO" -D "$W/dl"
(cd "$W/dl" && shasum -a 256 -c SHA256SUMS >/dev/null) || fail "Downloaded assets do not match SHA256SUMS"

# ── Windows ────────────────────────────────────────────
for t in $WIN_TARGETS; do
  mkdir -p "$W/$t" && unzip -q "$W/dl/hiveflow-$t.zip" -d "$W/$t"
done
say "Signing Windows binaries with the YubiKey..."
(cd "$DESKTOP" && SIGN_DIR="$W" WIN_TARGETS="$WIN_TARGETS" node -e '
const fs = require("fs");
for (const l of fs.readFileSync("electron-builder.env", "utf8").split("\n")) {
  const m = l.match(/^\s*([A-Z_0-9]+)\s*=\s*(.*?)\s*$/);
  if (m) process.env[m[1]] = m[2].replace(/^["\x27]|["\x27]$/g, "");
}
if (!process.env.YUBIKEY_PIN) { console.error("YUBIKEY_PIN missing"); process.exit(1); }
const sign = require("./scripts/yubikey-sign.js").default;
(async () => {
  for (const t of process.env.WIN_TARGETS.split(" ")) await sign({ path: `${process.env.SIGN_DIR}/${t}/hiveflow.exe` });
})().catch((e) => { console.error("sign failed:", e.message); process.exit(1); });
')
for t in $WIN_TARGETS; do
  f="$W/$t/hiveflow.exe"
  "$JAVA" -jar "$JSIGN" extract --format PEM "$f" >/dev/null 2>&1 || fail "$t: no signature"
  openssl pkcs7 -print_certs -in "$f.sig.pem" -noout | grep -q "CN=HIVEFLOW, INC." || fail "$t: unexpected signer"
  rm -f "$f.sig.pem"
  (cd "$W/$t" && zip -q -X "$W/out/hiveflow-$t.zip" hiveflow.exe)
  say "✓ $t signed"
done

# ── macOS ──────────────────────────────────────────────
set -a; . "$ENVFILE"; set +a
for t in $MAC_TARGETS; do
  mkdir -p "$W/$t" && tar -xzf "$W/dl/hiveflow-$t.tar.gz" -C "$W/$t"
  b="$W/$t/hiveflow"
  codesign --force --timestamp --options runtime --sign "$IDENTITY" "$b"
  codesign --verify --strict "$b"
  ditto -c -k --keepParent "$b" "$W/notarize-$t.zip"
  say "Notarizing $t..."
  status="$(xcrun notarytool submit "$W/notarize-$t.zip" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_SPECIFIC_PASSWORD" --wait --timeout 30m 2>&1 | sed -n 's/^ *status: //p' | tail -1)"
  [ "$status" = Accepted ] || fail "$t: notarization status '$status'"
  tar -C "$W/$t" -czf "$W/out/hiveflow-$t.tar.gz" hiveflow
  say "✓ $t signed + notarized"
done
unset APPLE_ID APPLE_TEAM_ID APPLE_APP_SPECIFIC_PASSWORD YUBIKEY_PIN

# ── checksums + upload ─────────────────────────────────
cp "$W/dl/"hiveflow-*-linux-musl.tar.gz "$W/out/"
(cd "$W/out" && shasum -a 256 hiveflow-* > SHA256SUMS)
host="$(uname -m)"; [ "$host" = arm64 ] && host=aarch64
v="$(tar -xzOf "$W/out/hiveflow-$host-apple-darwin.tar.gz" hiveflow > "$W/check" && chmod +x "$W/check" && "$W/check" --version)"
[ "$v" = "hiveflow ${TAG#v}" ] || fail "Version check failed: '$v'"

if [ "$DRY" = --dry-run ]; then
  say "Dry run: signed assets in $W/out (not uploaded)"; trap - EXIT; exit 0
fi
(cd "$W/out" && gh release upload "$TAG" -R "$REPO" --clobber \
  $(for t in $MAC_TARGETS; do printf 'hiveflow-%s.tar.gz ' "$t"; done) \
  $(for t in $WIN_TARGETS; do printf 'hiveflow-%s.zip ' "$t"; done) SHA256SUMS)
curl -fsSL "https://github.com/$REPO/releases/download/$TAG/SHA256SUMS" | diff -q - "$W/out/SHA256SUMS" >/dev/null \
  || fail "Published SHA256SUMS differs from the signed set"
say "✓ $TAG: Windows and macOS binaries signed and uploaded"
