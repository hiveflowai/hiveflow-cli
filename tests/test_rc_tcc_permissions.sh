#!/bin/bash
#
# Remote Control · carpetas protegidas de macOS (lib/core/remote.sh):
#   · la prueba de acceso distingue ok / denied (sin permiso) / blocked (colgada)
#   · el JSON de permisos viaja en register y en el latido
#   · el vigilante corta un comando atorado sobre una carpeta sin acceso,
#     lo anota y deja en paz a los comandos sobre carpetas con acceso
#   · el texto de ayuda dice qué carpeta y qué permiso dar
#
# Regresión de diciembre de 2026: "¿qué hay en el escritorio?" desde el iPhone
# dejaba `ls ~/Desktop` esperando el aviso de macOS en la Mac mini y la app solo
# mostraba "pensando". Sin red y fuera de macOS (HF_RC_TCC_FORCE). Bash 3.2.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
cd "$REPO_ROOT" || exit 1

TMP_DIR=$(mktemp -d)
export HF_CONFIG_DIR="$TMP_DIR/cfg"
export HF_CONFIG_FILE="$HF_CONFIG_DIR/config.json"
mkdir -p "$HF_CONFIG_DIR"
echo '{"remote":{"relay":"http:https://api.test/api/rc"},"auth":{"token":"tok"}}' > "$HF_CONFIG_FILE"
export HF_LANG=es HF_RC_TCC_FORCE=1 HF_RC_TCC_HOME="$TMP_DIR/home" HF_RC_TCC_PROBE_SECS=1 HF_RC_TCC_WAIT=1
export HF_RC_SID=s-tcc HOSTNAME=mini.local USER="${USER:-tester}"
unset TERM_PROGRAM HF_REPL_SESSION HF_RC_AGENT_ID HF_RC_REQUEST_ID
mkdir -p "$HF_RC_TCC_HOME/Desktop" "$HF_RC_TCC_HOME/Documents" "$HF_RC_TCC_HOME/Downloads"

BG=""
_cleanup() { [ -n "$BG" ] && kill $BG 2>/dev/null; chmod 755 "$HF_RC_TCC_HOME/Documents" 2>/dev/null; rm -rf "$TMP_DIR"; }
trap _cleanup EXIT INT TERM

HF_C_BOLD=''; HF_C_RESET=''
hf_t() { if [ "$HF_LANG" = "es" ] && [ $# -ge 2 ] && [ -n "$2" ]; then printf '%s' "$2"; else printf '%s' "$1"; fi; }
hf_config_get() { jq -r "$1 // empty" "$HF_CONFIG_FILE" 2>/dev/null; }
hf_auth_token() { echo tok; }
hf_ok() { echo "  ✓ $*"; }; hf_err() { echo "  ✗ $*" >&2; }; hf_warn() { echo "  ! $*"; }; hf_dim() { echo "  $*"; }
hf_metric() { :; }

# shellcheck source=../lib/core/remote.sh disable=SC1091
source "$REPO_ROOT/lib/core/remote.sh"

PASS=0; FAIL=0
_assert() { if [ "$2" = "$3" ]; then PASS=$((PASS+1)); echo "  ✓ $1"; else FAIL=$((FAIL+1)); echo "  ✗ $1 — esperado [$3], obtuve [$2]"; fi; }
_assert_contains() { case "$3" in *"$2"*) PASS=$((PASS+1)); echo "  ✓ $1" ;; *) FAIL=$((FAIL+1)); echo "  ✗ $1 — no contiene [$2]: $3" ;; esac; }

# Escritorio "colgado": ls sobre él espera para siempre (como con el aviso de TCC)
DESK="$HF_RC_TCC_HOME/Desktop"
ls() { case "$*" in *"$DESK"*) sleep 30 ;; *) command ls "$@" ;; esac; }

echo "=== prueba de acceso"
_assert "carpeta accesible → ok" "$(_hf_rc_probe_folder "$HF_RC_TCC_HOME/Downloads")" "ok"
_assert "carpeta colgada → blocked" "$(_hf_rc_probe_folder "$DESK")" "blocked"
if [ "$(id -u)" != "0" ]; then
  chmod 000 "$HF_RC_TCC_HOME/Documents"
  _assert "sin permiso → denied" "$(_hf_rc_probe_folder "$HF_RC_TCC_HOME/Documents")" "denied"
  chmod 755 "$HF_RC_TCC_HOME/Documents"
fi
_assert "carpeta inexistente → ok (nada que pedir)" "$(_hf_rc_probe_folder "$TMP_DIR/nope")" "ok"

echo "=== permisos de la sesión"
START=$(date +%s)
_hf_rc_probe_permissions
_assert "las tres en paralelo (≤ 3 s)" "$([ $(( $(date +%s) - START )) -le 3 ] && echo si || echo no)" "si"
_assert "JSON de permisos" "$(_hf_rc_permissions_json)" '{"desktop":"blocked","documents":"ok","downloads":"ok"}'
_assert "faltantes" "$(_hf_rc_permissions_missing)" "desktop"
_assert "argumento para jq" "$(_hf_rc_permissions_arg | jq -c .)" '{"desktop":"blocked","documents":"ok","downloads":"ok"}'

echo "=== viaja en register y latido"
BODIES="$TMP_DIR/bodies"; : > "$BODIES"
curl() {
  local a prev="" url=""
  for a in "$@"; do [ "$prev" = "-d" ] && printf '%s\n' "$a" >> "$BODIES"; case "$a" in http*) url="$a" ;; esac; prev="$a"; done
  case "$url" in */heartbeat) printf '{"ok":true}\n200' ;; */register) printf '{"session_id":"s-tcc","conversation_id":"c1"}' ;; *) printf '{}' ;; esac
}
_hf_relay_register s-tcc
_assert "register lleva permissions" "$(sed -n 1p "$BODIES" | jq -c .permissions)" '{"desktop":"blocked","documents":"ok","downloads":"ok"}'
_hf_relay_heartbeat s-tcc
_assert "el latido lleva permissions" "$(sed -n 2p "$BODIES" | jq -r .permissions.desktop)" "blocked"
rm -f "$(_hf_rc_state_dir)/permissions.json"; : > "$BODIES"
_hf_relay_heartbeat s-tcc
_assert "sin probar: el latido no manda permissions" "$(sed -n 1p "$BODIES" | jq -r 'has("permissions")')" "false"

echo "=== vigilante"
mkfifo "$DESK/espera" "$HF_RC_TCC_HOME/Downloads/espera"
( cat "$DESK/espera" & cat "$HF_RC_TCC_HOME/Downloads/espera" & wait ) &
BG=$!
sleep 2
HIT="$(_hf_rc_tcc_watch "$BG")"
_assert "corta el comando sobre la carpeta sin acceso" "$HIT" "desktop"
sleep 0.5
_assert "el cat del Escritorio ya no existe" "$(pgrep -f "cat $DESK/espera" >/dev/null && echo vivo || echo muerto)" "muerto"
_assert "el de Descargas (con acceso) sigue" "$(pgrep -f "cat $HF_RC_TCC_HOME/Downloads/espera" >/dev/null && echo vivo || echo muerto)" "vivo"
_assert "queda anotado en los permisos" "$(_hf_rc_permissions_json | jq -r .desktop)" "blocked"
HF_RC_TCC_WAIT=999
_assert "antes del tope de espera no corta nada" "$(_hf_rc_tcc_watch "$BG")" ""
pkill -P "$BG" 2>/dev/null; kill "$BG" 2>/dev/null; BG=""

echo "=== ayuda"
H="$(_hf_rc_tcc_hint "desktop documents")"
_assert_contains "nombra las carpetas" "Escritorio, Documentos" "$H"
_assert_contains "nombra la máquina" "en mini:" "$H"
_assert_contains "dice qué permiso" "Acceso total al disco" "$H"
_assert_contains "servicio de launchd → /bin/bash" "agrega /bin/bash" "$H"
_assert_contains "desde Terminal → Terminal" "agrega Terminal" "$(TERM_PROGRAM=Apple_Terminal _hf_rc_tcc_hint desktop)"
_assert_contains "en inglés" "Full Disk Access" "$(HF_LANG=en _hf_rc_tcc_hint desktop)"
W="$(_hf_rc_tcc_warn)"
_assert_contains "aviso al conectar" "macOS no deja que HiveFlow lea: Escritorio" "$W"
echo '{"desktop":"ok","documents":"ok","downloads":"ok"}' > "$(_hf_rc_state_dir)/permissions.json"
_assert "con todo ok no avisa" "$(_hf_rc_tcc_warn)" ""

echo "=== negado de inmediato: la tarea menciona la carpeta"
echo '{"desktop":"denied","documents":"ok","downloads":"denied"}' > "$(_hf_rc_state_dir)/permissions.json"
_assert "pregunta por el escritorio" "$(_hf_rc_tcc_mentioned "¿Qué hay en el Escritorio?")" "desktop"
_assert "respuesta en inglés con la ruta" "$(_hf_rc_tcc_mentioned "ls: /Users/x/Desktop: Operation not permitted")" "desktop"
_assert "documentos sí tiene acceso: no avisa" "$(_hf_rc_tcc_mentioned "abre Documentos")" ""
_assert "varias" "$(_hf_rc_tcc_mentioned "mueve de Descargas al escritorio")" "desktop downloads"
_assert "nada que ver" "$(_hf_rc_tcc_mentioned "corre los tests")" ""

echo ""
echo "Results: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
