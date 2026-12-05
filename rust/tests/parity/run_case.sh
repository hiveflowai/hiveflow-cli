#!/usr/bin/env bash
# Corre el MISMO comando con el CLI de bash y con el de Rust contra el backend
# falso y compara: código de salida, stdout (sin colores) y peticiones al backend.
#
#   tests/parity/run_case.sh <nombre> <rules.json|-> <config.json|-> -- <args del CLI…>
#   STDIN_FILE=archivo  para alimentar stdin a ambos.
#   @PORT@ en config.json o en STDIN_FILE se reemplaza por el puerto del backend
#   falso de cada corrida (p. ej. URLs que el usuario teclea en un asistente).
# Sale 0 si todo coincide; deja los artefactos en $PARITY_OUT/<nombre>/ (default /tmp/hf-parity).
set -u
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
name="$1" rules="$2" cfg="$3"; shift 3; [ "${1:-}" = "--" ] && shift
out="${PARITY_OUT:-${TMPDIR:-/tmp}/hf-parity}/$name"; rm -rf "$out"; mkdir -p "$out"
rust_bin="${HF_RUST_BIN:-$repo/rust/target/debug/hiveflow}"
# [-] Versiones distintas a propósito: bash sigue en 1.x (paquete npm) y el binario de
# Rust es la distribución 2.x (versión de Cargo). Cada salida cambia la suya por <VERSION>.
bash_ver="$(sed -n 's/^HIVEFLOW_VERSION="\(.*\)"$/\1/p' "$repo/hiveflow.sh" | head -1)"
rust_ver="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo/rust/Cargo.toml" | head -1)"
strip() { sed -E $'s/\x1b\\[[0-9;?]*[a-zA-Z]//g; s/\x1b\\]8;;[^\x1b]*\x1b\\\\//g'; }
run_one() { # impl cmd...
  local impl="$1"; shift
  local d="$out/$impl"; mkdir -p "$d/home" "$d/cfg"
  local ver="$bash_ver"; [ "$impl" = rust ] && ver="$rust_ver"
  local vre="${ver//./\\.}"
  if [ "$cfg" != "-" ]; then cp "$cfg" "$d/cfg/config.json"; else echo '{}' > "$d/cfg/config.json"; fi
  python3 "$here/mock_backend.py" --log "$d/requests.jsonl" ${rules:+$( [ "$rules" != "-" ] && echo --rules "$rules")} --port-file "$d/port" >/dev/null 2>&1 &
  local pid=$!; for _ in $(seq 50); do [ -s "$d/port" ] && break; sleep 0.05; done
  [ -s "$d/port" ] || { echo "  ✗ $name: el backend falso no arrancó (¿rules.json inválido?)" >&2; echo 99 > "$out/mock_failed"; }
  local port; port="$(cat "$d/port")"
  # el config apunta al backend falso (ambas claves que usan los módulos)
  python3 - "$d/cfg/config.json" "$port" <<'PY'
import json,sys; p,port=sys.argv[1],sys.argv[2]; c=json.load(open(p))
u=f"http://127.0.0.1:{port}"
c=json.loads(json.dumps(c).replace("@PORT@",port)); c.setdefault("api",{})["url"]=u; c.setdefault("tickets",{})["api_url"]=u
json.dump(c,open(p,"w"),indent=2)
PY
  touch "$d/requests.jsonl"
  local stdin="${STDIN_FILE:-/dev/null}"
  if [ "$stdin" != /dev/null ] && grep -q '@PORT@' "$stdin" 2>/dev/null; then sed "s/@PORT@/$port/g" "$stdin" >"$d/stdin"; stdin="$d/stdin"; fi
  ( cd "$d/home" && HOME="$d/home" HF_CONFIG_DIR="$d/cfg" HIVEFLOW_CONFIG_DIR="$d/cfg" HF_CONFIG_FILE="$d/cfg/config.json" \
      HIVEFLOW_API_URL="${PARITY_API_URL-http://127.0.0.1:$port}" HIVEFLOW_NO_UPDATE=1 HIVEFLOW_NO_AUTO_UPDATE=1 HIVEFLOW_NO_UPDATE_CHECK=1 HF_LINKS=0 NO_COLOR=1 \
      PATH="${FAKE_BIN:+$FAKE_BIN:}$here/nobrowser:$PATH" env ${PARITY_ENV:-} \
      "$@" <"$stdin" >"$d/stdout.raw" 2>"$d/stderr.raw" ); echo $? > "$d/rc"
  kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
  strip <"$d/stdout.raw" | sed "s/127.0.0.1:$port/127.0.0.1:PORT/g; s#$d#<DIR>#g; s/hiveflow $vre/hiveflow <VERSION>/g; s/v$vre/v<VERSION>/g" >"$d/stdout"
  strip <"$d/stderr.raw" | sed "s/127.0.0.1:$port/127.0.0.1:PORT/g; s#$d#<DIR>#g; s/hiveflow $vre/hiveflow <VERSION>/g; s/v$vre/v<VERSION>/g" >"$d/stderr"
  sed "s/127.0.0.1:$port/127.0.0.1:PORT/g" "$d/cfg/config.json" >"$d/config"
  python3 -c "import json,sys;[print(json.dumps({k:v for k,v in json.loads(l).items()},sort_keys=True)) for l in open(sys.argv[1])]" "$d/requests.jsonl" >"$d/requests"
}
run_one bash "$repo/hiveflow.sh" "$@"
run_one rust "$rust_bin" "$@"
fail=0
[ -e "$out/mock_failed" ] && fail=1
for f in rc stdout requests config; do
  if ! diff -u "$out/bash/$f" "$out/rust/$f" >"$out/$f.diff"; then fail=1; echo "  ✗ $name: $f difiere ($out/$f.diff)"; fi
done
[ "${PARITY_STDERR:-0}" = "1" ] && { diff -u "$out/bash/stderr" "$out/rust/stderr" >"$out/stderr.diff" || { fail=1; echo "  ✗ $name: stderr difiere"; }; }
[ "$fail" -eq 0 ] && echo "  ✓ $name"
exit "$fail"
