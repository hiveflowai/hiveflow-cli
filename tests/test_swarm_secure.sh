#!/usr/bin/env bash
# tests/test_swarm_secure.sh — capa de seguridad del swarm (lib/core/swarm_secure.sh):
# firma HMAC, replay, desfase, tipos desconocidos, shell deshabilitado, validación
# de rutas, enrolamiento con secreto por device, auditoría y auth de Redis fuera de argv.
# Si el motor propietario (lib/engine) está presente, prueba también el daemon.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

export HOME="$TMP_DIR/home"
export CONFIG_DIR="$TMP_DIR/config"
export SWARM_DIR="$CONFIG_DIR/swarm"
export HIVEFLOW_ROOT="$ROOT"
export HF_LANG=en
mkdir -p "$HOME" "$SWARM_DIR"

# redis-cli falso: registra argv y si llegó REDISCLI_AUTH (sin su valor).
mkdir -p "$TMP_DIR/bin"
cat > "$TMP_DIR/bin/redis-cli" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "ARGV: $*" >> "$FAKE_REDIS_LOG"
printf 'AUTH_ENV: %s\n' "$([ -n "${REDISCLI_AUTH:-}" ] && echo set || echo unset)" >> "$FAKE_REDIS_LOG"
case "${*}" in *" ping"*|*" PING"*) echo PONG ;; esac
exit 0
EOF
chmod +x "$TMP_DIR/bin/redis-cli"
export PATH="$TMP_DIR/bin:$PATH"
export FAKE_REDIS_LOG="$TMP_DIR/redis.log"
: > "$FAKE_REDIS_LOG"

# shellcheck source=../lib/core/swarm_secure.sh
source "$ROOT/lib/core/swarm_secure.sh"

pass=0
ok()   { pass=$((pass + 1)); echo "  ok - $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
expect_reject() {  # expect_reject <reason-substring> <fn> <args...>
    local want="$1"; shift
    if "$@"; then fail "expected rejection ($want)"; fi
    [[ "$SS_REJECT_REASON" == *"$want"* ]] || fail "expected '$want', got '$SS_REJECT_REASON'"
}
perm_of() { if stat -f '%Lp' "$1" >/dev/null 2>&1; then stat -f '%Lp' "$1"; else stat -c '%a' "$1"; fi; }

# Firma una envoltura arbitraria (para casos que sign_task se niega a producir).
sign_raw() {  # sign_raw <json-sin-sig> <keyfile>
    local env="$1" sig
    sig="$(_ss_task_canonical "$env" | swarm_secure_hmac "$(cat "$2")")"
    printf '%s' "$env" | jq -c --arg s "$sig" '. + {sig:$s}'
}

swarm_secure_init_dirs
DEV=rb001
_ss_rand_hex 32 | _ss_write_secret "$(swarm_secure_device_key_file "$DEV")"      # lado parent
cp "$(swarm_secure_device_key_file "$DEV")" "$(swarm_secure_self_key_file)"      # lado hijo (mismo secreto)
chmod 600 "$(swarm_secure_self_key_file)"
mkdir -p "$HOME/asis-swarm/proj/main"

# ── HMAC ────────────────────────────────────────────────────
rfc="$(printf 'what do ya want for nothing?' | swarm_secure_hmac "$(printf 'Jefe' | od -An -tx1 | tr -d ' \n')")"
[ "$rfc" = 5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843 ] || fail "HMAC RFC 4231 vector"
ok "HMAC-SHA256 matches RFC 4231 test case 2"

# ── firma válida + replay ───────────────────────────────────
env="$(swarm_secure_sign_task "$DEV" ping '{}')"
swarm_secure_verify_task "$env" "$DEV" || fail "valid task rejected: $SS_REJECT_REASON"
ok "valid signed task accepted"
expect_reject "replayed nonce" swarm_secure_verify_task "$env" "$DEV"
ok "replayed task rejected"

# ── firma mala ──────────────────────────────────────────────
env="$(swarm_secure_sign_task "$DEV" git_pull "{\"dir\":\"$HOME/asis-swarm/proj/main\"}")"
tampered="$(printf '%s' "$env" | jq -c '.args.dir = "/etc"')"
expect_reject "bad signature" swarm_secure_verify_task "$tampered" "$DEV"
ok "tampered args rejected (bad signature)"
retyped="$(printf '%s' "$env" | jq -c '.type = "shell"')"
expect_reject "bad signature" swarm_secure_verify_task "$retyped" "$DEV"
ok "changed type rejected (bad signature)"
_ss_rand_hex 32 | _ss_write_secret "$TMP_DIR/other.key"
forged="$(swarm_secure_sign_task "$DEV" ping '{}' "$TMP_DIR/other.key")"
expect_reject "bad signature" swarm_secure_verify_task "$forged" "$DEV"
ok "task signed with another key rejected"
legacy='{"id":"1","type":"shell","payload":"touch /tmp/pwned"}'
expect_reject "unsigned" swarm_secure_verify_task "$legacy" "$DEV"
ok "legacy unsigned {type:shell,payload} rejected"
nosig="$(printf '%s' "$(swarm_secure_sign_task "$DEV" ping '{}')" | jq -c 'del(.sig)')"
expect_reject "missing signature" swarm_secure_verify_task "$nosig" "$DEV"
ok "missing signature rejected"
expect_reject "another device" swarm_secure_verify_task "$(swarm_secure_sign_task "$DEV" ping '{}')" rb002
ok "task for another device rejected"

# ── desfase ─────────────────────────────────────────────────
old=$(( $(date -u +%s) - 400 ))
stale="$(sign_raw "$(jq -nc --arg d "$DEV" --argjson ts "$old" '{v:1,id:"t-old",device:$d,type:"ping",args:{},nonce:"0123456789abcdef0123456789abcdef",ts:$ts}')" "$(swarm_secure_self_key_file)")"
expect_reject "stale" swarm_secure_verify_task "$stale" "$DEV"
ok "stale task (>5 min) rejected"
future=$(( $(date -u +%s) + 400 ))
fut="$(sign_raw "$(jq -nc --arg d "$DEV" --argjson ts "$future" '{v:1,id:"t-fut",device:$d,type:"ping",args:{},nonce:"fedcba9876543210fedcba9876543210",ts:$ts}')" "$(swarm_secure_self_key_file)")"
expect_reject "stale" swarm_secure_verify_task "$fut" "$DEV"
ok "future-dated task rejected"

# ── sin llave local ─────────────────────────────────────────
expect_reject "no device key" swarm_secure_verify_task "$(swarm_secure_sign_task "$DEV" ping '{}')" "$DEV" "$TMP_DIR/missing.key"
ok "device without key rejects everything"

# ── tipos desconocidos / allow-list ─────────────────────────
swarm_secure_sign_task "$DEV" rm_rf '{}' >/dev/null 2>&1 && fail "signer accepted unknown type"
ok "signer refuses unknown types"
unk="$(sign_raw "$(jq -nc --arg d "$DEV" --argjson ts "$(date -u +%s)" '{v:1,id:"t-unk",device:$d,type:"exec_anything",args:{},nonce:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",ts:$ts}')" "$(swarm_secure_self_key_file)")"
swarm_secure_verify_task "$unk" "$DEV" || fail "unknown-type envelope should pass signature: $SS_REJECT_REASON"
expect_reject "unknown task type" swarm_secure_validate_task "$unk"
ok "validly signed but unknown type rejected"

# ── shell deshabilitado por defecto ─────────────────────────
sh_env="$(swarm_secure_sign_task "$DEV" shell '{"cmd":"id"}')"
expect_reject "shell disabled" swarm_secure_validate_task "$sh_env"
ok "shell rejected by default (allow_shell=false)"
swarm_secure_policy_set allow_shell true
[ "$(perm_of "$SWARM_POLICY_FILE")" = 600 ] || fail "policy file must be 0600"
swarm_secure_validate_task "$sh_env" || fail "shell should be allowed with allow_shell=true: $SS_REJECT_REASON"
ok "shell allowed only with local allow_shell=true"
chmod 666 "$SWARM_POLICY_FILE"
expect_reject "shell disabled" swarm_secure_validate_task "$sh_env"
ok "world-writable policy file is ignored (deny)"
chmod 600 "$SWARM_POLICY_FILE"
swarm_secure_policy_set allow_shell false

# ── validación de argumentos ────────────────────────────────
v() { swarm_secure_validate_task "$(swarm_secure_sign_task "$DEV" "$1" "$2")"; }
v git_pull "{\"dir\":\"$HOME/asis-swarm/proj/main\"}" || fail "git_pull valid: $SS_REJECT_REASON"
expect_reject "inside" v git_pull '{"dir":"/etc"}'
expect_reject "inside" v git_pull "{\"dir\":\"$HOME/asis-swarm/../.ssh\"}"
ln -s /etc "$HOME/asis-swarm/evil"
expect_reject "inside" v git_pull "{\"dir\":\"$HOME/asis-swarm/evil\"}"
expect_reject "bad branch" v git_pull "{\"dir\":\"$HOME/asis-swarm/proj/main\",\"remote\":\"origin\",\"branch\":\"--upload-pack=x\"}"
expect_reject "unexpected arguments" v git_pull "{\"dir\":\"$HOME/asis-swarm/proj/main\",\"cmd\":\"id\"}"
ok "git_pull: path traversal, symlink escape, option injection and extra keys rejected"
expect_reject "preset" v run_tests "{\"dir\":\"$HOME/asis-swarm/proj/main\",\"preset\":\"rm -rf /\"}"
v run_tests "{\"dir\":\"$HOME/asis-swarm/proj/main\",\"preset\":\"npm\"}" || fail "run_tests valid"
ok "run_tests only accepts fixed presets"
expect_reject "bad repo" v worktree_create "{\"repo\":\"--upload-pack=touch /tmp/x\",\"branch\":\"main\",\"project\":\"proj\",\"dir\":\"$HOME/asis-swarm/proj/wt\"}"
expect_reject "inside" v worktree_create "{\"repo\":\"https://github.com/a/b.git\",\"branch\":\"main\",\"project\":\"proj\",\"dir\":\"$HOME/asis-swarm/other/wt\"}"
v worktree_create "{\"repo\":\"https://github.com/a/b.git\",\"branch\":\"feat/x\",\"project\":\"proj\",\"dir\":\"$HOME/asis-swarm/proj/wt\"}" || fail "worktree valid: $SS_REJECT_REASON"
ok "worktree_create validates repo url, branch and dir"
expect_reject "tool not allowed" v claude_task "{\"session\":\"s1\",\"worktree\":\"$HOME/asis-swarm/proj/main\",\"task\":\"hi\",\"tool\":\"bash\"}"
expect_reject "bad session" v claude_task "{\"session\":\"x;id\",\"worktree\":\"$HOME/asis-swarm/proj/main\",\"task\":\"hi\"}"
v claude_task "{\"session\":\"s1\",\"worktree\":\"$HOME/asis-swarm/proj/main\",\"task\":\"it's \$(id)\"}" || fail "claude_task valid"
ok "claude_task validates tool, session and worktree"

# ── claude sin --dangerously-skip-permissions por defecto ──
[ "$(swarm_secure_claude_auto_flag)" = "--permission-mode acceptEdits" ] || fail "default claude flag"
[ "$(HF_SWARM_CLAUDE_DANGEROUS=1 swarm_secure_claude_auto_flag)" = "--dangerously-skip-permissions" ] || fail "opt-in flag"
ok "claude uses normal permission mode unless explicitly opted in"

# ── acks firmados ───────────────────────────────────────────
ack="$(swarm_secure_sign_ack "$(swarm_secure_self_key_file)" "$DEV" t1 ok "hello")"
swarm_secure_verify_ack "$(swarm_secure_device_key_file "$DEV")" "$ack" || fail "ack verify"
swarm_secure_verify_ack "$(swarm_secure_device_key_file "$DEV")" "$(printf '%s' "$ack" | jq -c '.output="evil"')" && fail "tampered ack accepted"
ok "acks are signed and tampering is detected"

# ── enrolamiento con secreto por device ─────────────────────
if command -v openssl >/dev/null 2>&1; then
    TOKEN="$(_ss_rand_hex 16)"
    PARENT_DIR="$TMP_DIR/parent"; CHILD_DIR="$TMP_DIR/child"
    req="$( SWARM_SECURE_DIR="$CHILD_DIR"; swarm_secure_enroll_request '{"name":"rb009","ip":"10.0.0.9","token":"leak"}' "$TOKEN" )"
    printf '%s' "$req" | grep -q leak && fail "token travelled in the enrollment request"
    printf '%s' "$req" | grep -q "$TOKEN" && fail "token travelled in the enrollment request"
    ok "enrollment request carries an HMAC proof, not the token"
    expect_reject "invalid token" swarm_secure_enroll_verify "$req" "wrong-token"
    ok "enrollment with a wrong token rejected"
    swarm_secure_enroll_verify "$req" "$TOKEN" || fail "enroll verify: $SS_REJECT_REASON"
    ackj="$( SWARM_SECURE_DIR="$PARENT_DIR"; swarm_secure_enroll_issue "$req" "$TOKEN" )"
    nonce="$(printf '%s' "$req" | jq -r .nonce)"
    ( SWARM_SECURE_DIR="$CHILD_DIR"; swarm_secure_enroll_accept_ack "$(printf '%s' "$ackj" | jq -c '.proof="00"')" "$TOKEN" rb009 "$nonce" ) && fail "forged enroll ack accepted"
    ( SWARM_SECURE_DIR="$CHILD_DIR"; swarm_secure_enroll_accept_ack "$ackj" "$TOKEN" rb009 "$nonce" ) || fail "enroll ack"
    cmp -s "$PARENT_DIR/keys/rb009.key" "$CHILD_DIR/device.key" || fail "device keys differ"
    [ "$(perm_of "$PARENT_DIR/keys/rb009.key")" = 600 ] && [ "$(perm_of "$CHILD_DIR/device.key")" = 600 ] || fail "key perms"
    printf '%s' "$ackj" | grep -q "$(cat "$PARENT_DIR/keys/rb009.key")" && fail "device secret visible in ack"
    ok "per-device secret delivered encrypted (RSA-OAEP), stored 0600 on both sides"
else
    echo "  skip - openssl missing: enrollment tests"
fi

# ── Redis: contraseña fuera de argv ─────────────────────────
printf 'super-secret-pass' | _ss_write_secret "$(swarm_redis_pass_file)"
: > "$FAKE_REDIS_LOG"
swarm_redis 10.0.0.1 PING >/dev/null
grep -q 'super-secret-pass' "$FAKE_REDIS_LOG" && fail "redis password leaked to argv"
grep -q 'AUTH_ENV: set' "$FAKE_REDIS_LOG" || fail "REDISCLI_AUTH not provided"
ok "redis password passed via REDISCLI_AUTH, never argv"
jq -n '{role:"child", redis_tls:true, redis_cacert:"/x/ca.crt"}' > "$SWARM_DIR/role.json"
: > "$FAKE_REDIS_LOG"
SWARM_ROLE_FILE="$SWARM_DIR/role.json" swarm_redis 10.0.0.1 PING >/dev/null
grep -q -- '--tls --cacert /x/ca.crt' "$FAKE_REDIS_LOG" || fail "tls flags missing"
ok "redis --tls/--cacert used when configured"

# ── Redis ACL: un usuario por device ────────────────────────
SELF_KEY_BAK="$TMP_DIR/self.key.bak"; cp -p "$(swarm_secure_self_key_file)" "$SELF_KEY_BAK" 2>/dev/null || true
printf '%064d' 7 | _ss_write_secret "$(swarm_secure_self_key_file)"
p1="$(swarm_secure_acl_pass "$(swarm_secure_self_key_file)")"
p2="$(swarm_secure_acl_pass "$(swarm_secure_self_key_file)")"
[ -n "$p1" ] && [ "$p1" = "$p2" ] || fail "acl pass not deterministic"
[ "$p1" != "$(cat "$(swarm_secure_self_key_file)")" ] || fail "acl pass equals the device key"
ok "acl password derived from the device key (deterministic, not the key itself)"
jq -n '{role:"child", name:"rbx", redis_acl:true, redis_user:"enroll"}' > "$SWARM_DIR/role.json"
: > "$FAKE_REDIS_LOG"
SWARM_ROLE_FILE="$SWARM_DIR/role.json" swarm_redis 10.0.0.1 BRPOP asis:worker:rbx 5 >/dev/null
grep -q -- '--user dev-rbx' "$FAKE_REDIS_LOG" || fail "enrolled child should use dev-<name>"
grep -q "$p1" "$FAKE_REDIS_LOG" && fail "acl password leaked to argv"
grep -q 'AUTH_ENV: set' "$FAKE_REDIS_LOG" || fail "acl password not in REDISCLI_AUTH"
: > "$FAKE_REDIS_LOG"
SWARM_ROLE_FILE="$SWARM_DIR/role.json" swarm_redis 10.0.0.1 LPUSH asis:enroll:queue x >/dev/null
grep -q -- '--user enroll' "$FAKE_REDIS_LOG" || fail "enrollment should use the enroll user"
ok "enrolled child uses dev-<name>; enrollment calls use the enroll user"
rules="$(swarm_secure_acl_rules rbx | tr '\n' ' ')"
case "$rules" in *"~*"*|*"+@all"*|*"~asis:worker:*"*) fail "acl rules too broad: $rules" ;; esac
case "$rules" in *"-@all"*"+brpop"*) ;; *) fail "acl rules: $rules" ;; esac
ok "acl rules: deny-all base, only own queue/heartbeat + acks/enroll/inbox"
rm -f "$SWARM_DIR/role.json" "$(swarm_secure_self_key_file)"
[ -s "$SELF_KEY_BAK" ] && cp -p "$SELF_KEY_BAK" "$(swarm_secure_self_key_file)"

# Integración con un redis-server real (si está instalado): el usuario del device
# lee su fila pero no la de otro device ni puede usar ACL/KEYS.
REAL_RS="$(PATH="${PATH#"$TMP_DIR/bin:"}" command -v redis-server || true)"
REAL_RC="$(PATH="${PATH#"$TMP_DIR/bin:"}" command -v redis-cli || true)"
if [ -n "$REAL_RS" ] && [ -n "$REAL_RC" ]; then
    port=$(( 20000 + RANDOM % 20000 ))
    : > "$TMP_DIR/users.acl"
    "$REAL_RS" --port "$port" --bind 127.0.0.1 --save "" --appendonly no --aclfile "$TMP_DIR/users.acl" --daemonize yes --pidfile "$TMP_DIR/rs.pid" --dir "$TMP_DIR" >/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do "$REAL_RC" -p "$port" PING >/dev/null 2>&1 && break; sleep 0.2; done
    printf '%064d' 9 > "$TMP_DIR/k"
    dp="$(swarm_secure_acl_pass "$TMP_DIR/k")"
    mapfile -t R < <(swarm_secure_acl_rules rbx)
    "$REAL_RC" -p "$port" ACL SETUSER dev-rbx "${R[@]}" "#$(_ss_acl_hash "$dp")" >/dev/null
    rc() { REDISCLI_AUTH="$dp" "$REAL_RC" -p "$port" --user dev-rbx --no-auth-warning "$@" 2>&1; }
    [ "$(rc LPUSH asis:worker:rbx hi)" = 1 ] || fail "device cannot push to own queue"
    [ "$(rc SET asis:worker:rbx:heartbeat 1)" = OK ] || fail "device cannot set own heartbeat"
    for c in "LPUSH asis:worker:other x" "BRPOP asis:worker:other 1" "KEYS *" "ACL LIST"; do
        # shellcheck disable=SC2086
        out="$(set -f; rc $c)"; case "$out" in *NOPERM*) ;; *) fail "device allowed: $c -> $out" ;; esac
    done
    # Como en producción, el default también tiene contraseña: un hijo con la
    # contraseña equivocada no cae a un usuario con permisos.
    "$REAL_RC" -p "$port" ACL SETUSER default on '>adminpw' >/dev/null
    out="$(REDISCLI_AUTH=wrong "$REAL_RC" -p "$port" --user dev-rbx --no-auth-warning BRPOP asis:worker:rbx 1 2>&1 || true)"
    case "$out" in *WRONGPASS*NOAUTH*|*NOAUTH*) ;; *) fail "wrong password accepted: $out" ;; esac
    REDISCLI_AUTH=adminpw "$REAL_RC" -p "$port" --no-auth-warning SHUTDOWN NOSAVE >/dev/null 2>&1 || kill "$(cat "$TMP_DIR/rs.pid")" 2>/dev/null || true
    ok "real redis: device user limited to its own queue (other queues, KEYS, ACL denied)"
else
    echo "  skip - redis-server not installed: ACL integration"
fi
rm -f "$SWARM_DIR/role.json"
out="$(swarm_secure_redis_setup --ip 0.0.0.0 2>&1)" && fail "redis-setup accepted 0.0.0.0"
out="$(swarm_secure_redis_setup --ip 100.78.133.37 2>&1)"
printf '%s' "$out" | grep -q "$(cat "$(swarm_redis_pass_file)")" && fail "redis-setup printed the password"
conf="$SWARM_SECURE_DIR/redis-swarm.conf"
grep -q '^protected-mode yes' "$conf" && grep -q '^bind 127.0.0.1 100.78.133.37$' "$conf" && grep -q '^requirepass ' "$conf" || fail "redis conf"
[ "$(perm_of "$conf")" = 600 ] || fail "redis conf perms"
ok "redis-setup: requirepass, protected-mode yes, bind to given IP, 0600, never prints the password"

# ── auditoría ───────────────────────────────────────────────
swarm_secure_audit "$DEV" t9 shell rejected "test"
af="$SWARM_AUDIT_DIR/$DEV.log"
[ "$(perm_of "$af")" = 600 ] || fail "audit perms"
tail -1 "$af" | jq -e '.decision == "rejected" and .type == "shell"' >/dev/null || fail "audit entry"
ok "audit log per device, JSON lines, 0600"

# ── integración con el daemon (solo checkout interno con lib/engine) ──
if [ -f "$ROOT/lib/engine/swarm_daemon.sh" ] && [ "${BASH_VERSINFO[0]}" -ge 4 ]; then
    # shellcheck source=/dev/null
    source "$ROOT/lib/engine/swarm_common.sh"
    # shellcheck source=/dev/null
    source "$ROOT/lib/engine/swarm_role.sh"
    # shellcheck source=/dev/null
    source "$ROOT/lib/engine/swarm_daemon.sh"
    swarm_init_dirs
    jq -n --arg n "$DEV" '{role:"child", name:$n, redis_host:"127.0.0.1"}' > "$SWARM_ROLE_FILE"
    MARK="$TMP_DIR/pwned"
    run() { : > "$FAKE_REDIS_LOG"; swarm_daemon_dispatch 127.0.0.1 "$DEV" "$1" || true; wait; }

    run "$(jq -nc --arg c "touch $MARK" '{id:"x1",type:"shell",payload:$c}')"
    [ ! -e "$MARK" ] || fail "daemon executed legacy unsigned shell"
    ! grep -q 'asis:ack:x1' "$FAKE_REDIS_LOG" || fail "unauthenticated message got an ack"
    ok "daemon: unsigned shell payload not executed, no ack"

    bad="$(swarm_secure_sign_task "$DEV" shell "{\"cmd\":\"touch $MARK\"}" "$TMP_DIR/other.key")"
    run "$bad"
    [ ! -e "$MARK" ] || fail "daemon executed badly signed task"
    tail -1 "$SWARM_AUDIT_DIR/$DEV.log" | jq -e '.decision == "rejected" and (.reason | test("bad signature"))' >/dev/null || fail "audit bad sig"
    ok "daemon: bad signature rejected and audited"

    good_shell="$(swarm_secure_sign_task "$DEV" shell "{\"cmd\":\"touch $MARK\"}")"
    run "$good_shell"
    [ ! -e "$MARK" ] || fail "daemon ran shell with allow_shell=false"
    grep -q 'rejected: shell disabled' "$FAKE_REDIS_LOG" || fail "expected err ack for disabled shell"
    ok "daemon: signed shell refused while allow_shell=false (err ack sent)"

    run "$good_shell"
    tail -1 "$SWARM_AUDIT_DIR/$DEV.log" | jq -e '.reason == "replayed nonce"' >/dev/null || fail "daemon replay"
    ok "daemon: replay rejected"

    ping_env="$(swarm_secure_sign_task "$DEV" ping '{}')"
    run "$ping_env"
    ackline="$(grep "^ARGV: .* LPUSH asis:ack:" "$FAKE_REDIS_LOG" | head -1)"
    ackjson="${ackline#*LPUSH asis:ack:* }"
    swarm_secure_verify_ack "$(swarm_secure_device_key_file "$DEV")" "$ackjson" || fail "daemon ack not verifiable: $ackjson"
    ok "daemon: valid ping executed, ack signed with device key"

    swarm_secure_policy_set allow_shell true
    run "$(swarm_secure_sign_task "$DEV" shell "{\"cmd\":\"touch $MARK\"}")"
    [ -e "$MARK" ] || fail "shell should run with allow_shell=true"
    grep -q '"decision":"shell_exec"' "$SWARM_AUDIT_DIR/$DEV.log" || fail "shell exec not audited"
    ok "daemon: shell runs only with allow_shell=true and is audited with the command"
    swarm_secure_policy_set allow_shell false

    grep -q 'dangerously-skip-permissions' <(source "$ROOT/lib/engine/cli_orchestrator.sh"; declare -p CLI_AUTO_FLAGS) && fail "cli_orchestrator still defaults to --dangerously-skip-permissions"
    ok "cli_orchestrator: claude defaults to --permission-mode acceptEdits"
else
    echo "  skip - lib/engine not present (public checkout): daemon integration"
fi

echo "test_swarm_secure: $pass checks passed"
