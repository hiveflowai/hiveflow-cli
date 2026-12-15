#!/usr/bin/env bash
# lib/core/telemetry.sh — anonymous usage stats (PostHog), mirror of rust/src/core/telemetry.rs.
#
# Sends: subcommand NAME (never its arguments), exit code, duration, OS, version.
# Never prompts, paths, files or tokens. Fire-and-forget: curl in the background,
# 2 s max, the command never waits for it.
#
# Off: HIVEFLOW_TELEMETRY=0, DO_NOT_TRACK=1 or `hiveflow telemetry off`.
# See what would be sent without sending it: HIVEFLOW_TELEMETRY_DEBUG=1.
# A git checkout of the CLI (development) sends nothing unless HIVEFLOW_TELEMETRY=1.

HF_POSTHOG_KEY="${HIVEFLOW_POSTHOG_KEY:-phc_o4Ke3kmbCND8CpsCW8zneu4Bhznai6hFiEUdrTuDr87j}"
HF_POSTHOG_HOST="${HIVEFLOW_POSTHOG_HOST:-https://us.i.posthog.com}"

_hf_tel_lower() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]'; }

hf_telemetry_enabled() {
  local dnt flag cfg
  dnt="$(_hf_tel_lower "${DO_NOT_TRACK:-}")"
  case "$dnt" in ""|0|false|off|no) ;; *) return 1 ;; esac
  flag="$(_hf_tel_lower "${HIVEFLOW_TELEMETRY:-}")"
  case "$flag" in 0|false|off|no) return 1 ;; esac
  cfg="$(jq -r '.telemetry.enabled // empty' "$HF_CONFIG_FILE" 2>/dev/null)"
  [ "$cfg" = "false" ] && return 1
  case "$flag" in 1|true|on|yes) return 0 ;; esac
  # Development checkout: off by default
  [ -e "$HIVEFLOW_ROOT/.git" ] && return 1
  return 0
}

# Subcommand name from a closed list; anything else is "unknown" (never the text).
hf_telemetry_command_name() {
  case "${1:-}" in
    "") echo repl ;;
    --version|-v) echo version ;;
    --help|-h) echo help ;;
    -p|--print) echo print ;;
    agent|-agent|--agent) echo agent ;;
    update|swarm|remote|agents|memory|soul|brain|feed|ideas|goals|proactive|mail|env|loop|deploy|review|eval|intake|worker|blurb|tickets) echo "$1" ;;
    *) echo unknown ;;
  esac
}

_hf_tel_now_ms() {
  if [ -n "${EPOCHREALTIME:-}" ]; then
    local s="${EPOCHREALTIME/[.,]/}"; echo "${s:0:13}"
  else
    echo "$(( $(date +%s) * 1000 ))"
  fi
}

hf_telemetry_start() { HF_TEL_START_MS="$(_hf_tel_now_ms)"; HF_TEL_FIRST="${1:-}"; }

# Called from the EXIT trap with the exit status.
hf_telemetry_on_exit() {
  local code="${1:-0}"
  case "${HF_TEL_FIRST:-}" in telemetry|__telemetry) return 0 ;; esac
  hf_telemetry_enabled || return 0
  command -v curl >/dev/null 2>&1 || return 0
  local dur
  dur=$(( $(_hf_tel_now_ms) - ${HF_TEL_START_MS:-$(_hf_tel_now_ms)} ))
  # One-time notice (synchronous, stderr) the first time stats would be sent
  if [ "$(hf_config_get '.telemetry.notice_shown')" != "true" ]; then
    echo "$(hf_t "hiveflow: sending anonymous usage stats (command name, exit code, duration, OS, version; never arguments or code). Turn off: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1" "hiveflow: se mandan estadísticas de uso anónimas (nombre del comando, código de salida, duración, SO, versión; nunca argumentos ni código). Apagar: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1")" >&2
    _hf_tel_set_bool '.telemetry.notice_shown' true
  fi
  # Everything else (config reads, payload, curl) in a detached subshell: never delays the exit
  if [ "${HIVEFLOW_TELEMETRY_DEBUG:-0}" = "1" ]; then _hf_tel_send "$code" "$dur"; return 0; fi
  ( _hf_tel_send "$code" "$dur" </dev/null >/dev/null 2>&1 & ) 2>/dev/null
  return 0
}

_hf_tel_send() {
  local code="$1" dur="$2"
  {
    local anon uid distinct os payload installed identified
    anon="$(hf_config_get '.telemetry.anonymous_id')"
    if [ -z "$anon" ]; then
      anon="$(uuidgen 2>/dev/null | tr '[:upper:]' '[:lower:]')"
      [ -z "$anon" ] && anon="$(cat /proc/sys/kernel/random/uuid 2>/dev/null)"
      [ -z "$anon" ] && anon="anon-$(date +%s)-$RANDOM$RANDOM"
      hf_config_set '.telemetry.anonymous_id' "$anon"
    fi
    uid="$(hf_config_get '.auth.user_id')"
    distinct="${uid:-$anon}"
    os="$(uname -s 2>/dev/null | tr '[:upper:]' '[:lower:]')"
    case "$os" in darwin) os=macos ;; mingw*|msys*|cygwin*) os=windows ;; esac
    installed="$(hf_config_get '.telemetry.installed_sent')"
    identified="$(hf_config_get '.telemetry.identified')"
    payload="$(jq -cn \
      --arg key "$HF_POSTHOG_KEY" --arg did "$distinct" --arg anon "$anon" --arg uid "$uid" \
      --arg cmd "$(hf_telemetry_command_name "${HF_TEL_FIRST:-}")" --argjson code "$code" --argjson dur "$dur" \
      --arg os "$os" --arg arch "$(uname -m 2>/dev/null | sed "s/^arm64$/aarch64/")" --arg ver "$HIVEFLOW_VERSION" \
      --arg email "$(hf_config_get '.auth.email')" --arg name "$(hf_config_get '.auth.name')" \
      --arg installed "$installed" --arg identified "$identified" '
      def props(extra): {platform:"cli", app_version:$ver, cli_version:$ver, os:$os, arch:$arch, "$lib":"hiveflow-cli-bash"} + extra;
      {api_key:$key, batch: (
        (if $installed == "true" then [] else [{event:"cli_installed", distinct_id:$did, properties:props({})}] end)
        + (if $uid != "" and $identified != $uid then [{event:"$identify", distinct_id:$uid, properties:props({"$anon_distinct_id":$anon, "$set":({email:$email, name:$name} | with_entries(select(.value != "")))})}] else [] end)
        + [{event:"cli_command_run", distinct_id:$did, properties:props({command:$cmd, exit_code:$code, duration_ms:$dur})}]
      )}' 2>/dev/null)" || return 0
    [ -z "$payload" ] && return 0
    [ "$installed" = "true" ] || _hf_tel_set_bool '.telemetry.installed_sent' true
    [ -n "$uid" ] && [ "$identified" != "$uid" ] && hf_config_set '.telemetry.identified' "$uid"
    if [ "${HIVEFLOW_TELEMETRY_DEBUG:-0}" = "1" ]; then
      echo "hiveflow telemetry (debug, not sent): $payload" >&2
      return 0
    fi
    printf '%s' "$payload" | curl -s -m 2 -X POST -H 'Content-Type: application/json' --data-binary @- \
      "${HF_POSTHOG_HOST%/}/batch/" >/dev/null 2>&1
  }
  return 0
}

_hf_tel_set_bool() {
  local tmp; tmp="$(mktemp)"
  jq "$1 = $2" "$HF_CONFIG_FILE" > "$tmp" 2>/dev/null && mv "$tmp" "$HF_CONFIG_FILE" && chmod 600 "$HF_CONFIG_FILE"
  rm -f "$tmp" 2>/dev/null
}

# hiveflow telemetry on|off|status
hf_telemetry_cmd() {
  case "${1:-status}" in
    on)  _hf_tel_set_bool '.telemetry.enabled' true;  echo "$(hf_t "Telemetry: on" "Telemetría: activada")" ;;
    off) _hf_tel_set_bool '.telemetry.enabled' false; echo "$(hf_t "Telemetry: off" "Telemetría: desactivada")" ;;
    status)
      if hf_telemetry_enabled; then echo "$(hf_t "Telemetry: on" "Telemetría: activada")"; else echo "$(hf_t "Telemetry: off" "Telemetría: desactivada")"; fi
      echo "$(hf_t "  Sends: command name, exit code, duration, OS, CLI version. Never arguments, prompts, files or tokens." "  Manda: nombre del comando, código de salida, duración, SO, versión. Nunca argumentos, prompts, archivos ni tokens.")"
      echo "$(hf_t "  Off: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1" "  Apagar: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1")"
      ;;
    *) echo "hiveflow telemetry: on|off|status" >&2; return 1 ;;
  esac
}
