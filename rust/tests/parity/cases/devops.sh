#!/usr/bin/env bash
# Casos de paridad bash ↔ Rust del grupo devops (tickets, workers, metrics,
# intake, loop, deploy, review, eval). Uso:
#   rust/tests/parity/cases/devops.sh [filtro]
# Todo es local: backend falso (mock_backend.py), servidor de archivos falso,
# y gh / crontab / claude / npm / timeout falsos en el PATH (nada toca GitHub,
# el crontab real, ~/.config/hiveflow ni un backend real). Los repos de prueba
# y su "origin" son carpetas temporales.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
parity="$(cd "$here/.." && pwd)"
fx="$here/devops"
filter="${1:-}"
W="$(mktemp -d)"; W="$(cd "$W" && pwd -P)"
export PARITY_OUT="$W/out"
mkdir -p "$W/bin" "$W/fake" "$W/cfg" "$W/rules"
cp "$fx/bin/"* "$W/bin/"
export PATH="$W/bin:$PATH" FAKE_DIR="$W/fake" HOSTNAME=testhost
unset HF_METRICS_FILE HF_TRACE_DIR HF_EVAL_DIR HF_WT_ROOT HIVEFLOW_LANG GH_CASE CRONTAB_SEED CLAUDE_REPLY HF_WATCH_DRY

python3 "$fx/files_server.py" "$W/fport" >/dev/null 2>&1 &
fpid=$!; disown "$fpid" 2>/dev/null || true
trap 'kill $fpid 2>/dev/null; rm -rf "$W"' EXIT
for _ in $(seq 50); do [ -s "$W/fport" ] && break; sleep 0.05; done
F="http://127.0.0.1:$(cat "$W/fport")"

# ── Repo de prueba con origin local ──────────────────────────
R="$W/repos"; mkdir -p "$R"
git init -q --bare "$R/origin.git"
git clone -q "$R/origin.git" "$R/demo" 2>/dev/null
(
  cd "$R/demo" && git config user.email t@t && git config user.name t
  git checkout -q -b develop
  printf 'console.log(1)\n// FIXME: arreglar el parseo\n' > app.js
  printf '{"name":"demo","scripts":{"test":"exit 0"}}\n' > package.json
  printf 'test("parse", () => {})\n' > app.test.js   # hay suite: /tickets fix exige test de repro
  git add -A && git commit -q -m "init" && git push -q origin develop
  printf 'console.log(2)\n// FIXME: arreglar el parseo\n' > app.js
  git commit -q -am "fix: parseo" && git push -q origin develop
  git checkout -q -b fix/HF-9 && echo x > fix.txt && git add -A && git commit -q -m "fix(HF-9)" && git push -q origin fix/HF-9
  git checkout -q develop
)
SHA="$(git -C "$R/demo" rev-parse develop)"

# ── Tableros ─────────────────────────────────────────────────
BOARD='{"success":true,"data":{"_id":"k1","name":"Soporte","data":{"columns":[{"id":"todo","title":"To Do"},"In Progress","QA","Human in the loop"],
  "cards":{"todo":[{"id":"x1","ticketId":"HF-1","title":"Error 500 en demo api","description":"el endpoint /users falla","priority":"low","conversationId":"cv1"},
                   {"id":"x2","ticketId":"HF-2","title":"Botón roto","priority":"critical","autoAttempts":2,"conversationId":"cv2"}],
           "QA":[{"id":"x3","title":"Un título larguísimo que pasa de cincuenta caracteres sin ningún problema","priority":"high"}]}}}}'
CHAT='{"success":true,"data":{"_id":"ch1","data":{"conversations":[{"id":"cv1","messages":[{"sender":"user","text":"no carga"},{"sender":"bot","text":"lo reviso"}]}]}}}'
flood_cards="$(python3 -c 'import json;print(json.dumps([{"id":f"f{i}","column":"To Do"} for i in range(9)]))')"
FLOOD="{\"success\":true,\"data\":{\"data\":{\"columns\":[\"To Do\"],\"cards\":$flood_cards}}}"
WBOARD="{\"success\":true,\"data\":{\"_id\":\"b1\",\"name\":\"Content\",\"data\":{\"columns\":[\"To Do\",\"In Progress\",\"QA\",\"Human in the loop\"],
  \"workerHeartbeats\":{\"otro\":{\"host\":\"h\",\"paused\":true}},
  \"cards\":[{\"id\":\"c1\",\"title\":\"Reel de prueba\",\"description\":\"edita\",\"column\":\"To Do\",\"comments\":[{\"text\":\"hola\",\"createdAt\":5}],
    \"files\":[{\"name\":\"crudo.mp4\",\"url\":\"$F/ok/crudo.mp4\",\"size\":15},{\"name\":\"../../viejo.mov\",\"url\":\"$F/expired/viejo.mov\",\"key\":\"u/viejo.mov\"},{\"name\":\"perdido.mp4\",\"url\":\"$F/expired/perdido.mp4\"}]},
   {\"id\":\"c2\",\"title\":\"Otra\",\"column\":\"To Do\",\"autoAttempts\":2,\"priority\":\"low\"}]}}}"

rule() { printf '{"method":"%s","path":"%s","body":%s}' "$1" "$2" "$3"; }
rules() { local f="$W/rules/$1.json"; shift; local IFS=,; printf '[%s]\n' "$*" > "$f"; jq -e . "$f" >/dev/null 2>&1 || echo "  ✗ JSON inválido: $f" >&2; echo "$f"; }
cfg() { local f="$W/cfg/$1.json"; printf '%s\n' "$2" > "$f"; jq -e . "$f" >/dev/null 2>&1 || echo "  ✗ JSON inválido: $f" >&2; echo "$f"; }

pass=0; fail=0; failed=()
# pcase <nombre> <rules|-> <cfg|-> [extra-files…] -- <args…>
pcase() {
  local name="$1" rl="$2" cf="$3"; shift 3
  local extras=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do extras+=("$1"); shift; done
  shift
  if [ -n "$filter" ] && [[ "$name" != *"$filter"* ]]; then return 0; fi
  "$parity/run_case.sh" "$name" "$rl" "$cf" -- "$@" >/dev/null 2>&1
  if [ ! -e "$PARITY_OUT/$name/mock_failed" ] && python3 "$fx/normalize.py" "$PARITY_OUT/$name" ${extras[@]+"${extras[@]}"}; then
    pass=$((pass + 1)); echo "  ✓ $name"
  else
    fail=$((fail + 1)); failed+=("$name"); echo "  ✗ $name"
  fi
}

KCFG='"tickets":{"kanban_id":"k1","chat_id":"ch1","repos":{"demo":"'"$R/demo"'"}}'
RB="$(rules board "$(rule GET '^/api/app-instances/k1$' "$BOARD")" "$(rule GET '^/api/app-instances/ch1$' "$CHAT")")"

echo "== tickets"
pcase tickets_list_unconfigured - - -- tickets list
pcase tickets_list "$RB" "$(cfg k "{$KCFG}")" -- tickets list
KCFG_ES="{\"lang\":\"es\",$KCFG}"
pcase tickets_list_es "$RB" "$(cfg kes "$KCFG_ES")" -- tickets list
pcase tickets_list_down "$(rules down "$(rule GET '^/api/app-instances/k1$' '"<html>"')")" "$(cfg k2 "{$KCFG}")" -- tickets list
pcase tickets_unknown_sub - - -- tickets nope
pcase tickets_fix_usage - "$(cfg k3 "{$KCFG}")" -- tickets fix
pcase tickets_fix_notfound "$RB" "$(cfg k4 "{$KCFG}")" -- tickets fix HF-404
pcase tickets_fix_dry "$RB" "$(cfg k5 "{$KCFG}")" -- tickets fix HF-1 --dry-run
pcase tickets_fix_dry_es "$RB" "$(cfg k6 "$KCFG_ES")" -- tickets fix x3 --dry-run
export HF_WATCH_DRY=1
pcase tickets_watch_dry "$RB" "$(cfg k7 "{$KCFG}")" -- tickets watch
unset HF_WATCH_DRY
pcase tickets_watch_flood "$(rules flood "$(rule GET '^/api/app-instances/k1$' "$FLOOD")")" "$(cfg k8 "{$KCFG}")" -- tickets watch
pcase tickets_watch_unconfigured - - -- tickets watch
mkdir -p "$W/fake/sync"; printf 'fix/HF-9\n' > "$W/fake/sync/open_bot.txt"
export GH_CASE=sync
pcase tickets_sync "$RB" "$(cfg k9 "{$KCFG}")" home/gh.log -- tickets sync
unset GH_CASE
# /tickets fix completo (sin --dry-run): claude falso analiza y "edita" NOTES.md en el
# worktree, npm test falso en verde, git fetch/push contra el origin local, y el gh
# falso responde pr list --head (vacío) → pr create → pr view --json url → pr edit
# --add-label needs-test (no hay test de repro) → pr checks (pass) → pr merge (clase
# docs con automerge activo y 5 merges previos de docs en las métricas).
mkdir -p "$W/fake/fix"; printf 'https://github.com/t/demo/pull/7\n' > "$W/fake/fix/url.txt"; printf 'pass\n' > "$W/fake/fix/checks.txt"
for i in 1 2 3 4 5; do echo "{\"ts\":\"2026-01-01T00:00:00+00:00\",\"event\":\"pr_merged\",\"ticket\":\"D-$i\",\"change_class\":\"docs\"}"; done > "$W/fix_metrics.jsonl"
FIX_CFG="{\"tickets\":{\"kanban_id\":\"k1\",\"chat_id\":\"ch1\",\"repos\":{\"demo\":\"$R/demo\"},\"automerge\":{\"docs\":true}}}"
export GH_CASE=fix CLAUDE_TOUCH=NOTES.md HF_METRICS_FILE="$W/fix_metrics.jsonl"
export CLAUDE_REPLY='{"action":"fix","repos":["demo"],"plan":"Documentar el parseo","resumen":"doc"}'
pcase tickets_fix_full "$RB" "$(cfg kfix "$FIX_CFG")" home/gh.log -- tickets fix HF-1
# sin gate de test de repro: aviso directo al chat (hf_fix) + mover la card con .prUrls.
# Ojo: "false" en texto; el booleano false no apaga nada (hf_config_get = `jq -r '… // empty'`).
FIX_CFG2="{\"tickets\":{\"kanban_id\":\"k1\",\"chat_id\":\"ch1\",\"require_test\":\"false\",\"repos\":{\"demo\":\"$R/demo\"}}}"
pcase tickets_fix_full_notest "$RB" "$(cfg kfix2 "$FIX_CFG2")" home/gh.log -- tickets fix HF-1
unset GH_CASE CLAUDE_TOUCH HF_METRICS_FILE CLAUDE_REPLY
pcase tickets_cron_status - - home/crontab -- tickets cron
pcase tickets_cron_on - - home/crontab -- tickets cron on
printf '0 1 * * * echo keep\n*/5 * * * * x # hiveflow-tickets-watch\n' > "$W/seed_tickets"
export CRONTAB_SEED="$W/seed_tickets"
pcase tickets_cron_status_on - - home/crontab -- tickets cron status
pcase tickets_cron_off - - home/crontab -- tickets cron off
unset CRONTAB_SEED
pcase tickets_cron_bad - - -- tickets cron nope

echo "== metrics (tickets stats)"
now() { date -Iseconds; }
M="$W/metrics.jsonl"
{
  echo "{\"ts\":\"$(now)\",\"event\":\"fix_started\",\"ticket\":\"HF-1\",\"priority\":\"low\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"pr_created\",\"ticket\":\"HF-1\",\"repo\":\"demo\",\"duration_s\":400,\"tool\":\"claude\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"pr_created\",\"ticket\":\"HF-3\",\"repo\":\"demo\",\"duration_s\":200,\"tool\":\"codex\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"pr_merged\",\"ticket\":\"HF-1\",\"repo\":\"demo\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"pr_rejected\",\"ticket\":\"HF-3\",\"repo\":\"demo\",\"reason\":\"no era el bug correcto, había que tocar el middleware y no el controlador porque el problema era de auth\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"blocked\",\"ticket\":\"HF-4\",\"repo\":\"web\",\"reason\":\"empty_diff\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"blocked\",\"ticket\":\"HF-5\",\"repo\":\"demo\",\"reason\":\"sensitive_files\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"triaged_out\",\"ticket\":\"HF-6\",\"reason\":\"empty_diff\"}"
  echo "{\"ts\":\"$(now)\",\"event\":\"no_repro_test\",\"ticket\":\"HF-1\",\"repo\":\"demo\"}"
  echo "{\"ts\":\"2020-01-01T00:00:00+00:00\",\"event\":\"fix_started\",\"ticket\":\"OLD\"}"
} > "$M"
pcase stats_no_metrics - - -- tickets stats
export HF_METRICS_FILE="$M"
pcase stats_report - - -- tickets stats
pcase stats_report_es - "$(cfg mes '{"lang":"es"}')" -- tickets stats 30
pcase stats_report_none - - -- tickets stats 0
unset HF_METRICS_FILE
mkdir -p "$W/fake/rec"
printf 'fix/HF-1\tMERGED\thttps://gh/1\nfix/HF-2\tCLOSED\thttps://gh/2\nfeat/x\tMERGED\tu\n' > "$W/fake/rec/closed.txt"
printf 'No hace falta.\nYa estaba.\n' > "$W/fake/rec/comments.txt"
export GH_CASE=rec HF_METRICS_FILE=metrics.jsonl
pcase stats_reconcile "$RB" "$(cfg m2 "{$KCFG}")" home/gh.log home/metrics.jsonl -- tickets stats
unset GH_CASE HF_METRICS_FILE

echo "== workers"
WCLASSIC='"clasico":{"board_id":"b1","chat_id":"","every":10,"playbook":"Califica el lead\nY escribe el email","parallel":false,"columns":{"trigger":"To Do","working":"In Progress","review":"QA","human":"Human in the loop","error":"Error Auto"}}'
WCLAUDE='"editor":{"board_id":"b1","chat_id":"ch1","every":5,"playbook":"Edita el reel","engine":"claude","download_attachments":true,"timeout":60}'
WC="$(cfg w "{\"tickets\":{\"chat_id\":\"\"},\"workers\":{$WCLASSIC,$WCLAUDE}}")"
WCES="$(cfg wes "{\"lang\":\"es\",\"workers\":{$WCLASSIC,$WCLAUDE}}")"
# bash 3.2 (macOS) expande llaves dentro de "$(… "{a,b}" …)": los JSON con comas
# literales van en variables antes de pasarlos a rule/cfg.
REFRESH_BODY="{\"success\":true,\"data\":{\"url\":\"$F/ok/refirmado.bin\"},\"url\":\"$F/ok/refirmado.bin\"}"
INIT_BODY="{\"success\":true,\"data\":{\"uploadId\":\"U1\",\"key\":\"u/kanban/1-x.mp4\",\"partSize\":10,\"parts\":[{\"partNumber\":2,\"url\":\"$F/s3/p2\"},{\"partNumber\":1,\"url\":\"$F/s3/p1\"},{\"partNumber\":3,\"url\":\"$F/s3/p3\"}]}}"
RW="$(rules wb "$(rule GET '^/api/app-instances/b1$' "$WBOARD")" \
  "$(rule POST '^/api/files/refresh-url$' "$REFRESH_BODY")" \
  "$(rule POST '^/api/files/multipart/init$' "$INIT_BODY")" \
  "$(rule POST '^/api/files/multipart/complete$' '{"success":true,"data":{"id":"f-1","name":"edit.mp4","key":"u/kanban/1-x.mp4","url":"https://s3/get/1-x.mp4?sig=1","mimeType":"video/mp4","size":25}}')" \
  "$(rule GET '^/api/flows/by-app-instance/b1$' '{"success":true,"data":[{"_id":"f1","name":"Worker · Content","executionState":"active"},{"_id":"f2","name":"Otro","executionState":"paused"}]}')" \
  "$(rule PATCH '^/api/flows/f1/execution-state$' '{"success":true,"data":{"_id":"f1","executionState":"paused"}}')" \
  "$(rule PATCH '^/api/flows/bad/execution-state$' '{"success":false,"message":"Flow no encontrado"}')" \
  "$(rule DELETE '^/api/flows/f1$' '{"success":true,"message":"Flow eliminado"}')" \
  "$(rule POST '^/api/flows$' '{"success":true,"data":{"_id":"nf1"}}')")"
pcase worker_list_empty - - -- worker list
pcase worker_list - "$WC" -- worker
printf '*/10 * * * * x # hiveflow-worker-clasico\n' > "$W/seed_w"
export CRONTAB_SEED="$W/seed_w"
pcase worker_list_cron - "$WCES" -- worker list
unset CRONTAB_SEED
pcase worker_show_classic - "$WC" -- worker show clasico
pcase worker_show_new_es - "$WCES" -- worker show editor
pcase worker_show_missing - "$WC" -- worker show nope
pcase worker_set_timeout - "$WC" -- worker set clasico timeout 3600
pcase worker_set_bad_engine - "$WC" -- worker set clasico engine gpt
pcase worker_set_bad_cwd - "$WC" -- worker set clasico cwd relativo/x
pcase worker_set_cwd - "$WC" -- worker set clasico cwd "$R"
pcase worker_set_usage - "$WC" -- worker set clasico
pcase worker_rm - "$WC" home/crontab -- worker rm clasico
pcase worker_rm_flowid - "$WC" -- worker rm 0123456789abcdef01234567
pcase worker_cron_on - "$WC" home/crontab -- worker cron on editor
pcase worker_cron_on_classic - "$WC" home/crontab -- worker cron on clasico
pcase worker_cron_status - "$WC" home/crontab -- worker cron status editor
pcase worker_cron_usage - "$WC" -- worker cron on
pcase worker_bad_sub - "$WC" -- worker nope
pcase worker_flows "$RW" "$WC" -- worker flows b1
pcase worker_flows_all "$RW" "$WC" -- worker flows
pcase worker_flow_pause "$RW" "$WC" -- worker flow pause f1
pcase worker_flow_pause_bad "$RW" "$WC" -- worker flow resume bad
pcase worker_flow_rm "$RW" "$WC" -- worker flow rm f1
pcase worker_flow_create "$RW" "$WC" -- worker flow create b1
pcase worker_flow_usage "$RW" "$WC" -- worker flow nope
pcase worker_run_missing - "$WC" -- worker run nope
pcase worker_run_empty - "$WC" -- worker run clasico
pcase worker_run_rejected "$(rules rej "$(rule GET '^/api/app-instances/b1$' '{"success":false,"error":"API key revocada"}')")" "$WC" -- worker run clasico
pcase worker_run_paused "$(rules pau "$(rule GET '^/api/app-instances/b1$' '{"success":true,"data":{"data":{"workerHeartbeats":{"clasico":{"paused":true}},"cards":[{"id":"c1","column":"To Do"}]}}}')")" "$WC" -- worker run clasico
pcase worker_run_flood "$(rules wfl "$(rule GET '^/api/app-instances/b1$' "$FLOOD")")" "$WC" -- worker run clasico
pcase worker_run_claude "$RW" "$WC" home/claude.args home/.hiveflow/cards/c1/raw/crudo.mp4 home/.hiveflow/cards/c1/raw/viejo.mov -- worker run editor
pcase worker_run_claude_es "$RW" "$WCES" home/claude.args -- worker run editor
# subida multipart con un PUT presignado que falla (500) → POST /files/multipart/abort
INIT_FAIL_BODY="$(printf '%s' "$INIT_BODY" | sed 's#/s3/p#/s3/x#g')"
RWA="$(rules wabort "$(rule GET '^/api/app-instances/b1$' "$WBOARD")" "$(rule POST '^/api/files/refresh-url$' "$REFRESH_BODY")" \
  "$(rule POST '^/api/files/multipart/init$' "$INIT_FAIL_BODY")" "$(rule POST '^/api/files/multipart/abort$' '{"success":true}')")"
pcase worker_run_claude_abort "$RWA" "$WC" home/claude.args -- worker run editor
# /worker add: asistente por stdin (sin TTY hf_pick toma la primera opción); playbook
# vacío → la IA lo redacta (generate-worker-playbook); latido inmediato
printf 'nuevo\n\nCalifica leads entrantes\n\nn\n%s\n7\n\nn\n' "$R" > "$W/worker_add_in"
RADD="$(rules wadd "$(rule GET '^/api/app-instances\\?appType=kanban$' '{"success":true,"data":[{"_id":"b1","name":"Content"},{"_id":"b2","name":"Otro"}]}')" \
  "$(rule GET '^/api/app-instances/b1$' "$WBOARD")" \
  "$(rule POST '^/api/app-instances/b1/generate-worker-playbook$' '{"success":true,"data":{"playbook":"Revisa la web del lead\nRedacta el email"}}')")"
STDIN_FILE="$W/worker_add_in" pcase worker_add "$RADD" - cfg/config.json -- worker add

echo "== intake"
printf '{"title":"TypeError: x is undefined","message":"at parse()","level":"fatal","culprit":"src/parse.js","project":"demo"}\n' > "$W/alert.json"
printf '{"error":"Boom","level":"warning"}\n' > "$W/alert2.json"
printf 'no json' > "$W/alert_bad.json"
pcase intake_help - - -- intake
pcase intake_help_es - "$(cfg ies '{"lang":"es"}')" -- intake help
pcase intake_alert "$RB" "$(cfg i1 "{$KCFG}")" -- intake alert "$W/alert.json"
pcase intake_alert_es "$RB" "$(cfg i2 "$KCFG_ES")" -- intake alert "$W/alert2.json"
STDIN_FILE="$W/alert2.json" pcase intake_alert_stdin "$RB" "$(cfg i3 "{$KCFG}")" -- intake alert -
pcase intake_alert_bad "$RB" "$(cfg i4 "{$KCFG}")" -- intake alert "$W/alert_bad.json"
pcase intake_alert_missing "$RB" "$(cfg i5 "{$KCFG}")" -- intake alert "$W/nope.json"
pcase intake_alert_unconfigured - - -- intake alert "$W/alert.json"
EXIST='{"success":true,"data":{"data":{"cards":[{"id":"HF-alert-x","ticketId":"HF-alert-'"$(printf 'alert|demo|TypeError: x is undefined' | md5sum | cut -c1-8)"'"}]}}}'
pcase intake_alert_exists "$(rules ex "$(rule GET '^/api/app-instances/k1$' "$EXIST")")" "$(cfg i6 "{$KCFG}")" -- intake alert "$W/alert.json"
pcase intake_debt "$RB" "$(cfg i7 "{$KCFG}")" -- intake debt
pcase intake_audit "$RB" "$(cfg i8 "{$KCFG}")" -- intake audit
pcase intake_scan_none "$RB" "$(cfg i9 '{"tickets":{"kanban_id":"k1"}}')" -- intake scan

echo "== loop"
T="$W/traces"; mkdir -p "$T"
printf '%s\n' '{"ts":"x","ticket":"HF-1","iteration":0,"event":"loop_start","repo":"demo"}' \
  '{"ts":"x","ticket":"HF-1","iteration":1,"event":"tests_fail","failing":"abc123","detail":"1 failing"}' \
  '{"ts":"x","ticket":"HF-1","iteration":2,"event":"no_progress_stop","reason":"same"}' > "$T/HF-1.jsonl"
printf '%s\n' '{"ticket":"HF-2","iteration":1,"event":"tests_pass"}' > "$T/HF-2.jsonl"
pcase loop_help - - -- loop
pcase loop_help_es - "$(cfg les '{"lang":"es","loop":{"max_iterations":5}}')" -- loop help
pcase loop_stats_none - - -- loop stats
export HF_TRACE_DIR="$T"
pcase loop_stats - - -- loop stats
pcase loop_trace - - -- loop trace HF-1
pcase loop_trace_es - "$(cfg les2 '{"lang":"es"}')" -- loop trace HF-1
pcase loop_trace_missing - - -- loop trace nope
pcase loop_trace_usage - - -- loop trace
unset HF_TRACE_DIR

echo "== deploy"
export HF_METRICS_FILE=metrics.jsonl
pcase deploy_help - - -- deploy help
pcase deploy_none - - -- deploy
printf 'api=http://x/health\nsin-igual\nweb=http://y\n\n' > "$W/deploy_in"
STDIN_FILE="$W/deploy_in" pcase deploy_setup - - cfg/config.json -- deploy setup
D1_CFG="{\"deploy\":{\"targets\":[{\"name\":\"api\",\"url\":\"$F/health\"},{\"name\":\"web\",\"url\":\"$F/redirect\"},{\"name\":\"down\",\"url\":\"$F/down\"},{\"name\":\"gone\",\"url\":\"http://127.0.0.1:9/x\"}]}}"
pcase deploy_check - "$(cfg d1 "$D1_CFG")" home/metrics.jsonl -- deploy check
D2_CFG="{\"lang\":\"es\",\"deploy\":{\"targets\":[{\"name\":\"down\",\"url\":\"$F/down\"}]}}"
pcase deploy_watch - "$(cfg d2 "$D2_CFG")" home/metrics.jsonl -- deploy watch
unset HF_METRICS_FILE

echo "== review"
mkdir -p "$W/fake/rev0" "$W/fake/rev1"
printf '7\tAñade login\tana\n8\tOtro\tbeto\n' > "$W/fake/rev1/human.txt"
printf 'Añade login\n' > "$W/fake/rev1/title.txt"
printf 'diff --git a/x b/x\n+hola\n' > "$W/fake/rev1/diff.txt"
export GH_CASE=rev0
pcase review_none - "$(cfg r0 "{$KCFG}")" home/gh.log -- review
export GH_CASE=rev1 HF_METRICS_FILE=metrics.jsonl
pcase review_one_pr - "$(cfg r1 "{$KCFG}")" home/gh.log home/claude.args home/metrics.jsonl -- review 7
pcase review_repo_filter - "$(cfg r2 "{$KCFG}")" home/gh.log -- review repo otro
unset GH_CASE HF_METRICS_FILE

echo "== eval"
E="$W/eval"; mkdir -p "$E/runs"
printf '%s\n' '{"id":"EV-1","repo":"demo","title":"Arregla el parseo de fechas con zona horaria que se rompía en DST","expected_files":["app.js"]}' \
  '{"id":"EV-2","repo":"web","title":"Otro\tcon tab","expected_files":[]}' > "$E/cases.jsonl"
printf '%s\n' '{"case":"EV-1","tool":"claude","score":60}' '{"case":"EV-2","tool":"claude","score":40}' > "$E/runs/run-20260101-000000.jsonl"
printf '%s\n' '{"case":"EV-1","tool":"codex","score":85}' '{"case":"EV-2","tool":"codex","score":40}' > "$E/runs/run-20260102-000000.jsonl"
pcase eval_help - - -- eval
pcase eval_list_empty - - -- eval list
pcase eval_compare_none - - -- eval compare
pcase eval_add_usage - - -- eval add demo
pcase eval_add_norepo - - -- eval add nope abc
pcase eval_add_badsha - "$(cfg e1 "{$KCFG}")" -- eval add demo deadbeef
pcase eval_add - "$(cfg e2 "{$KCFG}")" cfg/eval/cases.jsonl -- eval add demo "$SHA"
pcase eval_run_empty - - -- eval run
export HF_EVAL_DIR="$E"
pcase eval_list - - -- eval list
pcase eval_compare - "$(cfg e3 '{"lang":"es"}')" -- eval compare
unset HF_EVAL_DIR

echo ""
echo "devops parity: $pass ok, $fail fail"
[ "$fail" -eq 0 ] || { printf '  failed: %s\n' "${failed[@]}"; echo "  artifacts: $PARITY_OUT (kept: PARITY_KEEP=1)"; }
[ "${PARITY_KEEP:-0}" = "1" ] && { trap 'kill $fpid 2>/dev/null' EXIT; echo "  kept $W"; }
[ "$fail" -eq 0 ]
