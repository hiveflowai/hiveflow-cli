#!/usr/bin/env bash
# Paridad del grupo "shell" (lib/core/repl.sh + lib/core/remote.sh).
# El REPL se alimenta por stdin (no TTY: lee líneas y sale en EOF, igual que bash).
#   bash rust/tests/parity/cases/shell.sh [filtro]
set -u
here="$(cd "$(dirname "$0")" && pwd)"
run="$here/../run_case.sh"
c="$here/shell"
cfg="$c/config.json"   # token falso: el REPL no arranca el onboarding
out_root="${PARITY_OUT:-${TMPDIR:-/tmp}/hf-parity}"
fail=0
only="${1:-}"

# Ids de sesión/hilo (fecha + aleatorio) y rutas temporales cambian en cada corrida.
norm() { sed -E 's#/(bash|rust)/home#/IMPL/home#g; s/[0-9]{8}-[0-9]{6}-[0-9a-f]{4,8}/<SID>/g; s/[0-9]{14}-[0-9a-f]{8}/<SID>/g; s/sess-[0-9a-f]{10}/sess-<ID>/g; s/run-[0-9a-f]{10}/run-<ID>/g; s/🧵 [0-9a-f]{8}/🧵 <HILO>/g; s/(api-reference\.md · [0-9]+ lines) · [0-9]{2}:[0-9]{2}/\1 · HH:MM/' |
  awk '/💡/{n++; if(n>1){print "  💡 <TIP aleatorio>"; next}}1'; }  # 1er tip fijo, luego $RANDOM
rediff() { # nombre
  local o="$out_root/$1" f ok=0
  for f in rc stdout requests config; do
    norm <"$o/bash/$f" >"$o/bash/$f.n"; norm <"$o/rust/$f" >"$o/rust/$f.n"
    diff -u "$o/bash/$f.n" "$o/rust/$f.n" >"$o/$f.diff" || { ok=1; echo "  ✗ $1: $f difiere ($o/$f.diff)"; }
  done
  [ "$ok" -eq 0 ] && echo "  ✓ $1"
  return "$ok"
}
case_() { # nombre rules cfg [stdin] -- args
  local name="$1" rules="$2" conf="$3" in="$4"; shift 4; [ "${1:-}" = "--" ] && shift
  [ -n "$only" ] && [[ "$name" != *"$only"* ]] && return 0
  STDIN_FILE="$in" bash "$run" "$name" "$rules" "$conf" -- "$@" >/dev/null 2>&1
  rediff "$name" || fail=1
}

# REPL por stdin
for s in help help_topics help_es status_mode misc slash_more exit eof; do
  case_ "shell-repl-$s" - "$cfg" "$c/$s.txt"
done
# remote como subcomando
case_ shell-remote-help - "$cfg" /dev/null -- remote
case_ shell-remote-help-es - "$cfg" /dev/null -- remote help --lang es
case_ shell-remote-list-empty - "$cfg" /dev/null -- remote list
case_ shell-remote-relay - "$cfg" /dev/null -- remote relay
case_ shell-remote-relay-set - "$cfg" /dev/null -- remote relay local:/tmp/hf-rc-parity
case_ shell-remote-status-none - "$cfg" /dev/null -- remote status
case_ shell-remote-logs-none - "$cfg" /dev/null -- remote logs run-nada
case_ shell-remote-stop-none - "$cfg" /dev/null -- remote stop
case_ shell-remote-sessions-array "$c/sessions_rules.json" "$cfg" /dev/null -- remote sessions
case_ shell-remote-sessions-500 "$c/sessions_500.json" "$cfg" /dev/null -- remote sessions
case_ shell-remote-add-local - "$cfg" /dev/null -- remote add n1 local /repo
case_ shell-remote-add-bad - "$cfg" /dev/null -- remote add n1 nope
case_ shell-remote-add-usage - "$cfg" /dev/null -- remote add
case_ shell-remote-control-noauth - - /dev/null -- remote control
case_ shell-remote-control-regfail "$c/register_fail.json" "$cfg" /dev/null -- remote control
case_ shell-remote-control-agent404 "$c/agents_empty.json" "$cfg" /dev/null -- remote control --agent Nadie
# -p y texto libre con CLIs de IA falsos (FAKE_BIN)
export FAKE_BIN="$c/bin"
case_ shell-p-claude - "$cfg" /dev/null -- -p "arregla el bug del login"
case_ shell-p-es - "$cfg" /dev/null -- -p "explica este código" --lang es
case_ shell-repl-freetext - "$cfg" "$c/freetext.txt"
unset FAKE_BIN
# runs de nodos (HF_RUNS_DIR con fixtures)
PARITY_ENV="HF_RUNS_DIR=$c/runs" case_ shell-remote-status-runs - "$cfg" /dev/null -- remote status
PARITY_ENV="HF_RUNS_DIR=$c/runs" case_ shell-remote-logs-tail - "$cfg" /dev/null -- remote logs run-aaaaaaaaaa
# Remote Control con relay local dentro del REPL: conecta, ya-conectada, sesiones, stop.
PARITY_ENV="HF_RC_SESSION_SEED=fijo USER=u HOSTNAME=h HF_RC_TCC_FORCE=0" case_ shell-repl-rc-local - "$cfg" "$c/rc_local.txt"
# /docs (GET /llms.txt), /ask y /llm (proveedores hiveflow y ollama contra el backend
# falso; @PORT@ = su puerto) y /tickets setup (GET /app-instances?appType=kanban|chat)
case_ shell-repl-docs "$c/docs_rules.json" "$cfg" "$c/docs.txt"
case_ shell-repl-ask-hiveflow "$c/ask_rules.json" "$c/config_llm_hiveflow.json" "$c/ask.txt"
case_ shell-repl-ask-ollama "$c/ask_rules.json" "$c/config_llm_ollama.json" "$c/ask.txt"
case_ shell-repl-llm-ollama "$c/ask_rules.json" "$cfg" "$c/llm_ollama.txt"
# Respuesta con forma {instances:[…]}: con la forma real del backend ({success,data:[…]}
# → array tras desenvolver) el jq de bash falla (`.instances` sobre un array) y no lista
# nada; Rust sí lista (diferencia intencional, ver docs/rust-port/CHECKLIST.md).
case_ shell-repl-tickets-setup "$c/tickets_setup_rules.json" "$cfg" "$c/tickets_setup.txt"
# /install con npm/python3 falsos y un PATH mínimo (ni gemini/codex/aider reales ni red):
# el stdout muestra los argumentos exactos de `npm install -g …` y `python3 -m pip …`.
# /install claude (curl https://claude.ai/install.sh | sh) no se prueba: bajaría de internet.
PARITY_ENV="PATH=$c/bin_install:$here/../nobrowser:/usr/bin:/bin" case_ shell-repl-install "-" "$cfg" "$c/install.txt"
for i in bash rust; do  # por si algún daemon quedó vivo
  for p in "$out_root"/shell-repl-rc-local/$i/cfg/rc/*/daemon.pid; do [ -f "$p" ] && kill "$(cat "$p")" 2>/dev/null; done
done
echo "shell: $fail"
exit "$fail"
