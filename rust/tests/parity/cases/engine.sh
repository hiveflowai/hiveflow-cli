#!/usr/bin/env bash
# Paridad bash ↔ Rust del grupo engine (agente nativo).
#   bash rust/tests/parity/cases/engine.sh          (requiere cargo build antes)
#
# Dos tipos de caso:
#  1. run_case.sh + mock_backend.py: proveedor "hiveflow" (proxy /api/cli/llm del
#     backend falso) → compara rc, stdout y las peticiones al backend.
#  2. llm_case: LLM falso con guion (engine/mock_llm.py, respuestas EN ORDEN) para
#     loops de varios turnos con tools en claude/chatgpt/gemini, modo interactivo y
#     reanudación de sesiones → compara rc, stdout, peticiones al LLM y el estado
#     final de la sesión.
# Sale ≠0 si algún caso difiere.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
parity="$(cd "$here/.." && pwd)"
repo="$(cd "$parity/../../.." && pwd)"
fx="$here/engine"
rust_bin="${HF_RUST_BIN:-$repo/rust/target/debug/hiveflow}"
out_root="${PARITY_OUT:-${TMPDIR:-/tmp}/hf-parity}"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
fails=0; total=0
strip() { sed -E $'s/\x1b\\[[0-9;?]*[a-zA-Z]//g; s/\x1b\\]8;;[^\x1b]*\x1b\\\\//g'; }

# Sin contexto de proyecto (cwd distinto entre impls) ni tools reales (las
# implementa otro grupo): payloads deterministas.
export HIVEFLOW_NO_PROJECT_CONTEXT=1 CODER_AGENT_TOOLS=" " HIVEFLOW_LANG=en
unset ANTHROPIC_API_KEY OPENAI_API_KEY GEMINI_API_KEY ANTHROPIC_MESSAGES_URL OPENAI_CHAT_COMPLETIONS_URL GEMINI_BASE_URL \
      HIVEFLOW_LLM_PROVIDER HIVEFLOW_LLM_KEY HIVEFLOW_LLM_MODEL HIVEFLOW_LLM_URL CODER_SYSTEM_PROMPT CODER_YES

cat >"$tmp/hf.json" <<'J'
{"llm":{"provider":"hiveflow"},"auth":{"token":"hf_parity.tok"}}
J
cat >"$tmp/ok.rules" <<'J'
[{"method":"POST","path":"^/api/cli/llm/v1/messages","body":{"content":[{"type":"text","text":"hola desde el proxy"},{"type":"text","text":"segunda línea"}],"stop_reason":"end_turn","usage":{"input_tokens":11,"output_tokens":4}}}]
J
cat >"$tmp/billing.rules" <<'J'
[{"method":"POST","path":"^/api/cli/llm/v1/messages","status":402,"body":{"type":"error","error":{"type":"billing_error","message":"no credits"}}}]
J
cat >"$tmp/apierr.rules" <<'J'
[{"method":"POST","path":"^/api/cli/llm/v1/messages","status":400,"body":{"type":"error","error":{"type":"invalid_request_error","message":"bad"}}}]
J

rc_case() { total=$((total+1)); bash "$parity/run_case.sh" "$@" || fails=$((fails+1)); }
rc_case engine_hiveflow_json      "$tmp/ok.rules"      "$tmp/hf.json" -- agent --json "hola"
rc_case engine_hiveflow_plain     "$tmp/ok.rules"      "$tmp/hf.json" -- agent "hola" "mundo"
rc_case engine_hiveflow_yes       "$tmp/ok.rules"      "$tmp/hf.json" -- agent --yes "con --yes"
rc_case engine_hiveflow_billing   "$tmp/billing.rules" "$tmp/hf.json" -- agent --json "hola"
rc_case engine_hiveflow_apierror  "$tmp/apierr.rules"  "$tmp/hf.json" -- agent "hola"
rc_case engine_no_provider_json   -                    -              -- agent --json "hola"
rc_case engine_no_provider        -                    -              -- agent "hola"
echo '{"llm":{"provider":"hiveflow"}}' >"$tmp/nologin.json"
rc_case engine_hiveflow_no_login  -                    "$tmp/nologin.json" -- agent "hola"
# Proveedor ollama: hf_agent_env apunta OPENAI_CHAT_COMPLETIONS_URL a <.llm.url>/v1/chat/completions
# (@PORT@ = puerto del backend falso, que hace de Ollama).
cat >"$tmp/ollama.json" <<'J'
{"llm":{"provider":"ollama","url":"http://127.0.0.1:@PORT@","model":"qwen3:8b"},"auth":{"token":"hf_parity.tok"}}
J
cat >"$tmp/ollama.rules" <<'J'
[{"method":"POST","path":"^/v1/chat/completions$","body":{"choices":[{"message":{"role":"assistant","content":"hola desde ollama"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":3}}}]
J
rc_case engine_ollama_json        "$tmp/ollama.rules"  "$tmp/ollama.json" -- agent --json "hola"
rc_case engine_ollama_plain       "$tmp/ollama.rules"  "$tmp/ollama.json" -- agent "hola"
# --plan registra read_file/grep_search/glob_files/web_fetch: sus definiciones las
# porta el grupo tools; hasta integrarlo difieren (ENGINE_PARITY_WITH_TOOLS=1 lo corre).
if [ "${ENGINE_PARITY_WITH_TOOLS:-0}" = "1" ]; then
  rc_case engine_hiveflow_plan_json "$tmp/ok.rules"    "$tmp/hf.json" -- agent --plan --json "migrar a X"
fi

# ── llm_case <name> <script.json> <provider> <stdin|-> <session_fixture|-> -- <args…>
llm_case() {
  local name="$1" script="$2" prov="$3" stdin="$4" sess="$5"; shift 5; [ "${1:-}" = "--" ] && shift
  local out="$out_root/$name"; rm -rf "$out"; mkdir -p "$out"; total=$((total+1))
  local impl
  for impl in bash rust; do
    local d="$out/$impl"; mkdir -p "$d/home" "$d/cfg" "$d/engine/sessions" "$d/work"
    echo '{}' >"$d/cfg/config.json"
    [ "$sess" != "-" ] && cp -R "$sess" "$d/engine/sessions/"
    [ -n "${WORK_FIXTURE:-}" ] && cp -R "$WORK_FIXTURE/." "$d/work/"
    python3 "$fx/mock_llm.py" --script "$script" --log "$d/llm.jsonl" --port-file "$d/port" >/dev/null 2>&1 &
    local pid=$!; for _ in $(seq 50); do [ -s "$d/port" ] && break; sleep 0.05; done
    local url="http://127.0.0.1:$(cat "$d/port")"; touch "$d/llm.jsonl"
    local bin="$rust_bin"; [ "$impl" = bash ] && bin="$repo/hiveflow.sh"
    ( cd "$d/work" && HOME="$d/home" HF_CONFIG_DIR="$d/cfg" HIVEFLOW_CONFIG_DIR="$d/cfg" HF_CONFIG_FILE="$d/cfg/config.json" \
        HIVEFLOW_ENGINE_DIR="$d/engine" HIVEFLOW_API_URL="http://127.0.0.1:9" HIVEFLOW_NO_UPDATE=1 HF_LINKS=0 NO_COLOR=1 \
        HIVEFLOW_LLM_PROVIDER="$prov" HIVEFLOW_LLM_KEY="sk-parity" \
        ANTHROPIC_MESSAGES_URL="$url/v1/messages" OPENAI_CHAT_COMPLETIONS_URL="$url/v1/chat/completions" GEMINI_BASE_URL="$url/v1beta" \
        "$bin" "$@" <"${stdin/#-//dev/null}" >"$d/stdout.raw" 2>"$d/stderr.raw" ); echo $? >"$d/rc"
    kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
    strip <"$d/stdout.raw" >"$d/stdout"; strip <"$d/stderr.raw" >"$d/stderr"
    python3 -c "import json,sys;[print(json.dumps(json.loads(l),sort_keys=True)) for l in open(sys.argv[1])]" "$d/llm.jsonl" | sed "s#$(cd "$d" && pwd -P)#<DIR>#g; s#$(cd "$d" && pwd)#<DIR>#g; s#$d#<DIR>#g" >"$d/requests"
    # estado de sesiones: messages.json normalizado + meta sin tiempos/ids
    : >"$d/sessions"
    local s
    for s in "$d/engine/sessions"/*/; do
      [ -d "$s" ] || continue
      jq -cS . "$s/messages.json" >>"$d/sessions" 2>/dev/null
      jq -cS 'del(.id, .created_at, .updated_at)' "$s/meta.json" >>"$d/sessions" 2>/dev/null
    done
    sort -o "$d/sessions" "$d/sessions"
  done
  local f bad=0
  for f in rc stdout requests sessions; do
    if ! diff -u "$out/bash/$f" "$out/rust/$f" >"$out/$f.diff"; then bad=1; echo "  ✗ $name: $f difiere ($out/$f.diff)"; fi
  done
  [ "$bad" -eq 0 ] && echo "  ✓ $name" || fails=$((fails+1))
}

llm_case engine_claude_tool_loop   "$fx/claude_tool_loop.json" claude  - - -- agent --json "lee el archivo"
llm_case engine_claude_iter_cap    "$fx/claude_always_tool.json" claude - - -- agent "en bucle"
llm_case engine_claude_max_tokens  "$fx/claude_max_tokens.json" claude - - -- agent --json "largo"
llm_case engine_openai_tool_loop   "$fx/openai_tool_loop.json" chatgpt - - -- agent --json "hola"
llm_case engine_gemini_tool_loop   "$fx/gemini_tool_loop.json" gemini  - - -- agent --json "hola"
llm_case engine_interactive_claude "$fx/claude_chat.json"      claude  "$fx/stdin_chat.txt" - -- agent
llm_case engine_interactive_gemini "$fx/gemini_chat.json"      gemini  "$fx/stdin_chat.txt" - -- agent
llm_case engine_resume_session     "$fx/claude_chat.json"      claude  "$fx/stdin_resume.txt" "$fx/20260101120000-abcd1234" -- agent --session 20260101120000-abcd1234
# contexto del proyecto como system prompt (AGENTS.md + skills + estructura)
HIVEFLOW_NO_PROJECT_CONTEXT= WORK_FIXTURE="$fx/project" llm_case engine_project_context "$fx/claude_chat.json" claude - - -- agent "hola"
HIVEFLOW_NO_PROJECT_CONTEXT= WORK_FIXTURE="$fx/project" llm_case engine_project_context_openai "$fx/openai_tool_loop.json" chatgpt - - -- agent "hola"
TOOL_LOOP_MAX_ITERATIONS=3 llm_case engine_claude_iter_cap3 "$fx/claude_always_tool.json" claude - - -- agent "en bucle"

echo "engine parity: $((total-fails))/$total ok"
[ "$fails" -eq 0 ]
