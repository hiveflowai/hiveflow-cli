#!/usr/bin/env bash
# Publishes a GitHub release of hiveflow to npm, so `npm install -g @hiveflow/cli`
# installs the native binary on macOS, Linux and Windows.
#
#   installer/npm-publish.sh v2.0.1             # build the 7 packages and publish them
#   installer/npm-publish.sh v2.0.1 --dry-run   # build, pack and test-install, publish nothing
#
# Run it after the release is signed (installer/sign-release.sh), so npm gets the signed
# binaries. It needs `gh` (to download the release) and an npm login with write access
# to the @hiveflow scope (~/.npmrc). The npm token never goes to GitHub: it is not a CI secret.
#
# Packages (see docs/rust-port/DISTRIBUTION.md):
#   @hiveflow/cli-<platform>-<arch>  just the binary in bin/, with os/cpu so npm only
#                                    installs the one that matches the machine
#   @hiveflow/cli                    bin/hiveflow.js (launcher) + the bash CLI as fallback,
#                                    with the six packages above as optionalDependencies
set -euo pipefail

REPO="hiveflowai/hiveflow-cli"
TAG="${1:-}"
DRY=0
[ "${2:-}" = "--dry-run" ] && DRY=1
case "$TAG" in v[0-9]*) ;; *) echo "usage: $0 v<version> [--dry-run]" >&2; exit 2 ;; esac
VERSION="${TAG#v}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"

say() { printf '  %s\n' "$*"; }
die() { printf '  ✗ %s\n' "$*" >&2; exit 1; }

command -v gh >/dev/null || die "gh is required"
command -v npm >/dev/null || die "npm is required"
command -v node >/dev/null || die "node is required"
if [ "$DRY" = 0 ]; then
  npm whoami >/dev/null 2>&1 || die "not logged in to npm (npm login, or a token in ~/.npmrc)"
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/hf-npm.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
ASSETS="$TMP/assets"; OUT="$TMP/pkgs"; mkdir -p "$ASSETS" "$OUT"

# target triple → npm platform-arch
TARGETS="aarch64-apple-darwin:darwin-arm64
x86_64-apple-darwin:darwin-x64
aarch64-unknown-linux-musl:linux-arm64
x86_64-unknown-linux-musl:linux-x64
x86_64-pc-windows-msvc:win32-x64
aarch64-pc-windows-msvc:win32-arm64"

say "Downloading $TAG from GitHub..."
gh release download "$TAG" -R "$REPO" -D "$ASSETS" -p 'hiveflow-*' -p SHA256SUMS
(cd "$ASSETS" && if command -v sha256sum >/dev/null; then sha256sum -c SHA256SUMS; else shasum -a 256 -c SHA256SUMS; fi) >/dev/null \
  || die "SHA256SUMS does not match the downloaded assets"
say "✓ assets verified"

# package.json for a platform package
platform_pkg_json() { # <name> <os> <cpu>
  node -e '
    const [name, os, cpu, version] = process.argv.slice(1);
    process.stdout.write(JSON.stringify({
      name, version,
      description: `The hiveflow CLI native binary for ${os}-${cpu}. Install @hiveflow/cli instead.`,
      os: [os], cpu: [cpu],
      files: ["bin"],
      license: "MIT",
      repository: { type: "git", url: "https://github.com/hiveflowai/hiveflow-cli.git" },
      publishConfig: { access: "public" }
    }, null, 2) + "\n");
  ' "$1" "$2" "$3" "$VERSION"
}

OPTIONAL=""
while IFS=: read -r target plat; do
  os="${plat%-*}"; cpu="${plat#*-}"; name="@hiveflow/cli-$plat"
  dir="$OUT/cli-$plat"; mkdir -p "$dir/bin"
  case "$target" in
    *windows*) unzip -q -o "$ASSETS/hiveflow-$target.zip" -d "$dir/bin"; bin="$dir/bin/hiveflow.exe" ;;
    *) tar -xzf "$ASSETS/hiveflow-$target.tar.gz" -C "$dir/bin"; bin="$dir/bin/hiveflow"; chmod 755 "$bin" ;;
  esac
  [ -s "$bin" ] || die "no binary in hiveflow-$target"
  platform_pkg_json "$name" "$os" "$cpu" > "$dir/package.json"
  printf '# %s\n\nThe native `hiveflow` binary for %s. Install [`@hiveflow/cli`](https://www.npmjs.com/package/@hiveflow/cli) instead.\n' "$name" "$plat" > "$dir/README.md"
  OPTIONAL="$OPTIONAL $name"
done <<EOF
$TARGETS
EOF

# Main package: the bash CLI files from the tag (fallback + resources) and the launcher.
say "Building @hiveflow/cli $VERSION..."
git -C "$HERE" fetch -q origin "refs/tags/$TAG:refs/tags/$TAG" 2>/dev/null || true
main="$OUT/cli"; mkdir -p "$main/bin"
git -C "$HERE" archive "$TAG" hiveflow.sh install.sh lib/core lib/agent lib/skills README.md GUIDE.md SECURITY.md \
  | tar -x -C "$main"
cp "$HERE/bin/hiveflow.js" "$main/bin/hiveflow.js"
chmod 755 "$main/bin/hiveflow.js" "$main/hiveflow.sh"
node -e '
  const fs = require("fs");
  const [src, dest, version, ...opt] = process.argv.slice(1);
  const p = JSON.parse(fs.readFileSync(src, "utf8"));
  p.version = version;
  p.description = "Hiveflow CLI: AI agents, flows and coding CLIs from your terminal (native binary for macOS, Linux and Windows).";
  const bin = "bin/hiveflow.js";
  p.bin = { hiveflow: bin, hive: bin, hf: bin, flow: bin };
  p.files = ["bin/", "hiveflow.sh", "install.sh", "lib/core/", "lib/agent/", "lib/skills/", "README.md", "GUIDE.md", "SECURITY.md"];
  // chmod breaks `npm install` on Windows; the launcher runs hiveflow.sh through bash
  delete p.scripts;
  p.optionalDependencies = Object.fromEntries(opt.map(n => [n, version]));
  p.engines = { node: ">=14" };
  fs.writeFileSync(dest, JSON.stringify(p, null, 2) + "\n");
' "$HERE/package.json" "$main/package.json" "$VERSION" $OPTIONAL

# Pack everything
for d in "$OUT"/cli-* "$main"; do (cd "$d" && npm pack -q --pack-destination "$OUT" >/dev/null); done
ls "$OUT"/*.tgz | sed 's|.*/|  · |'

# Test-install for this machine: main package + the local platform tarball.
plat="$(node -p 'process.platform + "-" + process.arch')"
say "Test install ($plat)..."
prefix="$TMP/prefix"; mkdir -p "$prefix"
npm install -g -q --prefix "$prefix" --no-audit --no-fund --omit=optional \
  "$OUT/hiveflow-cli-$plat-$VERSION.tgz" "$OUT/hiveflow-cli-$VERSION.tgz" >/dev/null 2>&1 \
  || die "npm install of the packed tarballs failed"
got="$("$prefix/bin/hiveflow" --version 2>&1 || true)"
[ "$got" = "hiveflow $VERSION" ] || die "test install: '$got', expected 'hiveflow $VERSION'"
say "✓ npm install → $got"

if [ "$DRY" = 1 ]; then
  keep="${TMPDIR:-/tmp}/hf-npm-$VERSION"; rm -rf "$keep"; cp -R "$OUT" "$keep"
  say "Dry run: packages in $keep (not published)"
  exit 0
fi

# Publish: the platform packages first, so @hiveflow/cli never points at missing ones.
publish() { # <dir> <name>
  if npm view "$2@$VERSION" version >/dev/null 2>&1; then say "· $2@$VERSION already on npm"; return; fi
  # No output redirect: with 2FA, npm prints the "Authenticate your account at" link (or the
  # OTP prompt) on stdout and needs a TTY; with stdout sent to /dev/null it fails at once
  # with EOTP. Run this script in a normal terminal, not from a non-interactive shell.
  (cd "$1" && npm publish --access public) || die "npm publish $2 failed"
  say "✓ $2@$VERSION"
}
for d in "$OUT"/cli-*/; do publish "$d" "$(node -p "require('$d/package.json').name")"; done
publish "$main" "@hiveflow/cli"

say "Published. Install: npm install -g @hiveflow/cli"
