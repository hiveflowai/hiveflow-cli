#!/usr/bin/env bash
# Paridad del grupo "tools" (permisos, hooks, MCP).
#
# Estos módulos no tienen comando de primer nivel: en bash se llega a ellos
# por los slash commands del REPL (/permissions, /hooks, /mcp en
# lib/core/repl.sh) y por el motor agéntico (hiveflow agent). Ninguno de los
# dos está portado todavía (grupos shell y engine), así que estos casos
# FALLAN hoy del lado de Rust ("Invalid option"); quedan listos para cuando el
# REPL de Rust despache los slash commands a permissions::cli / hooks::cli /
# mcp_client::cli. Mientras tanto la paridad se verifica dentro del crate:
# cargo test compara cada handler y cada CLI contra el bash original
# (rust/src/agent/tools/tests/*.rs).
#
#   bash rust/tests/parity/cases/tools.sh        # corre los 3 casos
set -u
here="$(cd "$(dirname "$0")" && pwd)"
run="$here/../run_case.sh"
cfg="$here/tools/config.json"   # token falso: el REPL de bash no arranca el onboarding
fail=0
for c in repl_permissions repl_hooks repl_mcp; do
  STDIN_FILE="$here/tools/$c.txt" bash "$run" "tools_$c" - "$cfg" -- || fail=1
done
exit "$fail"
