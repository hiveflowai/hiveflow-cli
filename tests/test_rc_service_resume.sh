#!/bin/bash
#
# Remote Control · el servicio retoma su conversación al reiniciarse
# (lib/core/remote.sh, hf_remote_control):
#   · servicio (HF_RC_RESTART_ON_UPDATE=1) con conversación guardada → register
#     pide esa conversation_id en vez de abrir una nueva
#   · `/remote control new` sigue abriendo una nueva
#   · fuera del servicio (REPL) no se fuerza: la conversación sigue al hilo
#
# Regresión del 2 dic 2026: la Mac mini se actualizó sola al terminar una tarea
# larga pedida desde el iPhone y el teléfono pasó a una conversación vacía.
# Sin red (curl stubeado). Bash 3.2.

set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
cd "$REPO_ROOT" || exit 1

TMP_DIR=$(mktemp -d)
export HF_CONFIG_DIR="$TMP_DIR/cfg" HF_CONFIG_FILE="$TMP_DIR/cfg/config.json"
mkdir -p "$HF_CONFIG_DIR"
echo '{"remote":{"relay":"http:https://api.test/api/rc"},"auth":{"token":"tok"}}' > "$HF_CONFIG_FILE"
export HF_LANG=es HF_RC_SESSION_SEED=servicio-fijo HOSTNAME=mini.local USER="${USER:-tester}"
unset HF_REPL_SESSION HF_RC_AGENT_ID HF_RC_REQUEST_ID TERM_PROGRAM
trap 'pkill -f "_hf_rc_daemon" 2>/dev/null; rm -rf "$TMP_DIR"' EXIT

HF_C_BOLD=''; HF_C_RESET=''
hf_t() { if [ "$HF_LANG" = "es" ] && [ $# -ge 2 ] && [ -n "$2" ]; then printf '%s' "$2"; else printf '%s' "$1"; fi; }
hf_config_get() { jq -r "$1 // empty" "$HF_CONFIG_FILE" 2>/dev/null; }
hf_auth_token() { echo tok; }
hf_ok() { :; }; hf_err() { :; }; hf_warn() { :; }; hf_dim() { :; }; hf_metric() { :; }; hf_env_tag() { echo test; }

# shellcheck source=../lib/core/remote.sh disable=SC1091
source "$REPO_ROOT/lib/core/remote.sh"
# Sin daemon real ni prueba de carpetas: solo interesa qué pide register
_hf_rc_daemon() { :; }
_hf_rc_probe_permissions() { :; }

BODIES="$TMP_DIR/bodies"
curl() {
  local a prev="" url=""
  for a in "$@"; do [ "$prev" = "-d" ] && printf '%s\n' "$a" >> "$BODIES"; case "$a" in http*) url="$a" ;; esac; prev="$a"; done
  case "$url" in */register) printf '{"session_id":"x","conversation_id":"conv-nueva","conversation_messages":1}' ;; *) printf '{}' ;; esac
}

PASS=0; FAIL=0
_assert() { if [ "$2" = "$3" ]; then PASS=$((PASS+1)); echo "  ✓ $1"; else FAIL=$((FAIL+1)); echo "  ✗ $1 — esperado [$3], obtuve [$2]"; fi; }
conv_pedida() { tail -1 "$BODIES" | jq -r '.conversation_id // "ninguna"'; }
sdir() { HF_RC_SID="$(hf_remote_session "$PWD")" _hf_rc_state_dir; }

: > "$BODIES"
mkdir -p "$(sdir)"; printf 'conv-de-antes' > "$(sdir)/conversation"

HF_RC_RESTART_ON_UPDATE=1 hf_remote_control >/dev/null 2>&1
_assert "servicio reiniciado: retoma su conversación" "$(conv_pedida)" "conv-de-antes"

rm -f "$(sdir)/daemon.pid"; printf 'conv-de-antes' > "$(sdir)/conversation"
HF_RC_RESTART_ON_UPDATE=1 hf_remote_control new >/dev/null 2>&1
_assert "servicio con 'new': abre otra" "$(tail -1 "$BODIES" | jq -r '.new_conversation // false')" "true"

rm -f "$(sdir)/daemon.pid"; printf 'conv-de-antes' > "$(sdir)/conversation"
HF_RC_RESTART_ON_UPDATE=0 hf_remote_control >/dev/null 2>&1
_assert "REPL: no fuerza la guardada" "$(conv_pedida)" "ninguna"

rm -f "$(sdir)/daemon.pid" "$(sdir)/conversation"
HF_RC_RESTART_ON_UPDATE=1 hf_remote_control >/dev/null 2>&1
_assert "servicio sin conversación guardada: el backend decide" "$(conv_pedida)" "ninguna"
_assert "y queda guardada la que dio el backend" "$(cat "$(sdir)/conversation")" "conv-nueva"

echo ""
echo "Results: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
