#!/usr/bin/env bash
# Casos de paridad del núcleo: despacho de hiveflow.sh, i18n, /env, auth.
set -u
here="$(cd "$(dirname "$0")" && pwd)"; run="$here/../run_case.sh"; c="$here/core"
fail=0; t() { "$run" "$@" || fail=$((fail+1)); }
t core-version            - -                -- --version
t core-version-short      - -                -- -v
t core-help-en            - -                -- --help
t core-help-es            - "$c/es.json"     -- --help
t core-unknown-en         - -                -- --nope
t core-unknown-es         - "$c/es.json"     -- --nope
t core-p-noprompt         - -                -- -p
t core-p-noprompt-es      - "$c/es.json"     -- -p ""
t core-p-noauth           - -                -- -p "hola"
t core-env-show           - -                -- env
t core-env-show-auth      - "$c/auth.json"   -- env
t core-env-local          - -                -- env local
t core-env-dev-es         - "$c/es.json"     -- env dev
t core-env-host           - -                -- env 10.0.0.75:3001
t core-env-domain         - -                -- env example.com/
t core-env-prod           - -                -- env prod
t core-env-reset          - "$c/auth.json"   -- env reset
t core-tickets-bad        - -                -- tickets nope
echo "core: $fail fallos"; exit "$fail"
