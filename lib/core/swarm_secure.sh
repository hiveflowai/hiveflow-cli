#!/usr/bin/env bash
# ==========================================
# swarm_secure.sh — capa de seguridad del swarm de devices
# ==========================================
# Inspirado en NVIDIA NemoClaw/OpenShell: deny-by-default, aprobación del
# operador y credenciales que nunca viajan en argv ni dentro del agente.
#
#   · Redis con requirepass (archivo 0600) + TLS opcional. La contraseña se
#     pasa a redis-cli por REDISCLI_AUTH (entorno), nunca en argv.
#   · Cada device enrolado recibe un secreto propio (HMAC-SHA256). El secreto
#     viaja cifrado con la llave pública RSA del hijo (OAEP), no en claro.
#   · Toda tarea lleva {v,id,device,type,args,nonce,ts,sig}. El daemon rechaza
#     firma mala, replays (cache de nonces) y tareas viejas (>5 min).
#   · Tareas tipadas en allow-list con validación de argumentos. `shell` libre
#     solo si la política LOCAL del device dice allow_shell=true (default false).
#   · Auditoría por device, append-only, 0600.
#
# Este módulo es público (lib/core) y lo cargan los módulos del motor swarm.
# No imprime nunca secretos.
#
# SS_REJECT_REASON lo leen quienes llaman (daemon, enroll, tests).
# shellcheck disable=SC2034

type hf_t >/dev/null 2>&1 || hf_t() { if [ "${HF_LANG:-en}" = "es" ] && [ -n "${2:-}" ]; then printf '%s' "$2"; else printf '%s' "$1"; fi; }

: "${SWARM_DIR:=${CONFIG_DIR:-$HOME/.config/coder-cli}/swarm}"
SWARM_SECURE_DIR="$SWARM_DIR/secure"
SWARM_AUDIT_DIR="$SWARM_DIR/audit"
SWARM_POLICY_FILE="${HF_SWARM_POLICY_FILE:-$SWARM_DIR/policy.json}"
SWARM_SECURE_MAX_SKEW="${HF_SWARM_MAX_SKEW:-300}"
SWARM_SECURE_TASK_TYPES="ping status git_pull run_tests worktree_create claude_task claude_start claude_stop claude_logs shell"
SWARM_SECURE_TOOLS="claude gemini codex aider hiveflow"
SWARM_SECURE_TEST_PRESETS="npm pnpm yarn pytest cargo go make"
SS_REJECT_REASON=""

# ─── utilidades ───────────────────────────────────────────────

swarm_secure_init_dirs() {
    ( umask 077; mkdir -p "$SWARM_SECURE_DIR/keys" "$SWARM_AUDIT_DIR" )
    chmod 700 "$SWARM_SECURE_DIR" "$SWARM_SECURE_DIR/keys" "$SWARM_AUDIT_DIR" 2>/dev/null || true
}

# Escribe stdin a un archivo 0600 (sin ventana con permisos abiertos).
_ss_write_secret() {
    local f="$1"
    ( umask 077; mkdir -p "$(dirname "$f")"; cat > "$f.tmp.$$" && mv -f "$f.tmp.$$" "$f" )
    chmod 600 "$f" 2>/dev/null || true
}

_ss_sha256_hex() {
    if command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 -r | awk '{print $1}'
    elif command -v sha256sum >/dev/null 2>&1; then
        sha256sum | awk '{print $1}'
    else
        shasum -a 256 | awk '{print $1}'
    fi
}

_ss_rand_hex() {
    local n="${1:-32}"
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex "$n"
    else
        od -An -tx1 -N "$n" /dev/urandom | tr -d ' \n'
    fi
}

_ss_now() { date -u +%s; }

# hex → secuencia \xHH para printf '%b' (solo caracteres hex, seguro)
_ss_hex_esc() { printf '%s' "$1" | sed 's/../\\x&/g'; }

# HMAC-SHA256(key_hex, stdin) → hex. La llave nunca va en argv (printf es builtin
# y openssl solo recibe datos por stdin). RFC 2104.
swarm_secure_hmac() {
    local key="$1" i ipad="" opad="" b hx
    key="$(printf '%s' "$key" | tr 'A-F' 'a-f')"
    if ! [[ "$key" =~ ^[0-9a-f]+$ ]] || (( ${#key} % 2 )); then
        key="$(printf '%s' "$1" | _ss_sha256_hex)"
    fi
    (( ${#key} > 128 )) && key="$(printf '%b' "$(_ss_hex_esc "$key")" | _ss_sha256_hex)"
    while (( ${#key} < 128 )); do key="${key}00"; done
    for (( i = 0; i < 64; i++ )); do
        b=$(( 16#${key:i*2:2} ))
        printf -v hx '%02x' $(( b ^ 0x36 )); ipad+="$hx"
        printf -v hx '%02x' $(( b ^ 0x5c )); opad+="$hx"
    done
    local inner
    inner="$( { printf '%b' "$(_ss_hex_esc "$ipad")"; cat; } | _ss_sha256_hex )"
    { printf '%b' "$(_ss_hex_esc "$opad")"; printf '%b' "$(_ss_hex_esc "$inner")"; } | _ss_sha256_hex
}

# Comparación sin atajos por prefijo (se comparan los hashes de ambos lados).
_ss_eq() {
    [ "$(printf '%s' "$1" | _ss_sha256_hex)" = "$(printf '%s' "$2" | _ss_sha256_hex)" ]
}

_ss_word_in() { local w="$1" list="$2" x; for x in $list; do [ "$x" = "$w" ] && return 0; done; return 1; }

_ss_timeout() {
    local secs="$1"; shift
    if command -v timeout >/dev/null 2>&1; then timeout "$secs" "$@"
    elif command -v gtimeout >/dev/null 2>&1; then gtimeout "$secs" "$@"
    else "$@"; fi
}

# ─── política local del device ────────────────────────────────

# La política solo se respeta si el archivo no es escribible por grupo/otros.
_ss_policy_ok() {
    [ -f "$SWARM_POLICY_FILE" ] || return 1
    [ -z "$(find "$SWARM_POLICY_FILE" -perm -022 2>/dev/null)" ] || return 1
    jq -e 'type == "object"' "$SWARM_POLICY_FILE" >/dev/null 2>&1
}

swarm_secure_policy_get() {
    local key="$1" def="${2:-}" v=""
    if _ss_policy_ok; then
        v="$(jq -r --arg k "$key" '.[$k] // empty | tostring' "$SWARM_POLICY_FILE" 2>/dev/null)"
    fi
    printf '%s' "${v:-$def}"
}

swarm_secure_policy_set() {
    local key="$1" val="$2"
    case "$key" in
        allow_shell|claude_dangerous)
            [ "$val" = true ] || [ "$val" = false ] || { echo "allow: true|false" >&2; return 1; } ;;
        *) echo "$(hf_t "Unknown policy key: $key" "Clave de política desconocida: $key")" >&2; return 1 ;;
    esac
    local cur='{}'
    [ -f "$SWARM_POLICY_FILE" ] && cur="$(cat "$SWARM_POLICY_FILE")"
    printf '%s' "$cur" | jq --arg k "$key" --argjson v "$val" '.[$k] = $v' | _ss_write_secret "$SWARM_POLICY_FILE"
}

swarm_secure_shell_allowed() { [ "$(swarm_secure_policy_get allow_shell false)" = true ]; }

# Flag de autonomía para claude: modo de permisos normal + --allowedTools de la
# plantilla. El modo viejo (--dangerously-skip-permissions) es opt-in explícito.
swarm_secure_claude_auto_flag() {
    if [ "${HF_SWARM_CLAUDE_DANGEROUS:-0}" = 1 ] || [ "$(swarm_secure_policy_get claude_dangerous false)" = true ]; then
        printf '%s' "--dangerously-skip-permissions"
    else
        printf '%s' "--permission-mode acceptEdits"
    fi
}

# ─── auditoría ────────────────────────────────────────────────

swarm_secure_audit() {
    local device="$1" id="$2" type="$3" decision="$4" reason="${5:-}" extra="${6:-}"
    [ -z "$extra" ] && extra='{}'
    printf '%s' "$extra" | jq -e . >/dev/null 2>&1 || extra='{}'
    local safe_dev
    safe_dev="$(printf '%s' "$device" | tr -c 'A-Za-z0-9._-' '_')"
    [ -z "$safe_dev" ] && safe_dev="unknown"
    local f="$SWARM_AUDIT_DIR/${safe_dev}.log"
    ( umask 077; mkdir -p "$SWARM_AUDIT_DIR"
      jq -nc --arg d "$device" --arg id "$id" --arg t "$type" --arg dec "$decision" \
             --arg r "$reason" --argjson x "$extra" --arg host "$(hostname 2>/dev/null)" \
          '{ts:(now|todate), host:$host, device:$d, id:$id, type:$t, decision:$dec, reason:$r} + $x' >> "$f" )
    chmod 600 "$f" 2>/dev/null || true
}

# ─── Redis: auth + TLS ────────────────────────────────────────

swarm_redis_pass_file() { printf '%s' "${HF_SWARM_REDIS_PASS_FILE:-$SWARM_SECURE_DIR/redis.pass}"; }

# swarm_redis <host> <args...>  — redis-cli con auth por entorno y TLS si aplica.
swarm_redis() {
    local host="$1"; shift
    local role_file="${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}"
    local port=6379 tls=false cacert="" cert="" key=""
    if [ -f "$role_file" ]; then
        local conf
        conf="$(jq -r '[(.redis_port // 6379), (.redis_tls // false), (.redis_cacert // ""), (.redis_cert // ""), (.redis_key // "")] | map(tostring) | join("\u001f")' "$role_file" 2>/dev/null)"
        if [ -n "$conf" ]; then
            IFS=$'\x1f' read -r port tls cacert cert key <<< "$conf"
        fi
    fi
    local -a opts=(-h "$host" -p "${port:-6379}")
    if [ "$tls" = true ]; then
        opts+=(--tls)
        [ -n "$cacert" ] && opts+=(--cacert "$cacert")
        [ -n "$cert" ] && opts+=(--cert "$cert")
        [ -n "$key" ] && opts+=(--key "$key")
    fi
    local pf user=""
    pf="$(swarm_redis_pass_file)"
    # Usuario ACL: un hijo enrolado entra como dev-<nombre> con una contraseña
    # derivada de su llave (swarm_secure_acl_pass); lo de enrolamiento va con el
    # usuario de role.json (.redis_user, p. ej. "enroll"). Sin usuario = default.
    local acl_user=""
    acl_user="$(swarm_secure_acl_self_user "$@")"
    if [ -n "$acl_user" ]; then
        user="$acl_user"
    elif [ -f "$role_file" ]; then
        user="$(jq -r '.redis_user // empty' "$role_file" 2>/dev/null)"
    fi
    [ -n "$user" ] && opts+=(--user "$user")
    # Subshell: la contraseña vive solo en el entorno de este redis-cli.
    # SWARM_REDIS_TIMEOUT=<s> limita la llamada (p. ej. pings de conectividad).
    (
        if [ -z "${REDISCLI_AUTH:-}" ] && [ -n "$acl_user" ]; then
            REDISCLI_AUTH="$(swarm_secure_acl_pass "$(swarm_secure_self_key_file)")"; export REDISCLI_AUTH
        elif [ -z "${REDISCLI_AUTH:-}" ] && [ -r "$pf" ]; then
            REDISCLI_AUTH="$(cat "$pf")"; export REDISCLI_AUTH
        fi
        if [ -n "${SWARM_REDIS_TIMEOUT:-}" ]; then
            _ss_timeout "$SWARM_REDIS_TIMEOUT" redis-cli "${opts[@]}" "$@"
        else
            redis-cli "${opts[@]}" "$@"
        fi
    )
}

# ─── Redis ACL: un usuario por device ─────────────────────────
# Cada hijo enrolado entra como dev-<nombre>. Su contraseña se deriva de su
# llave de device (HMAC, dominio propio), así que no se reparte nada nuevo: el
# parent y el hijo ya la tienen desde el enrolamiento. Solo puede leer su fila y
# su latido, mandar acks/inbox y re-enrolarse; no ve las colas de los demás.
# El usuario "enroll" (contraseña compartida, archivo redis.pass del hijo) solo
# puede pedir enrolamiento. El default (parent) conserva acceso completo.

swarm_secure_acl_pass() {
    local kf="$1"
    [ -s "$kf" ] || return 1
    printf 'hfswarm-redis-acl-v1' | swarm_secure_hmac "$(cat "$kf")"
}

# Imprime dev-<nombre> si este device es un hijo enrolado con ACL activo y la
# llamada no es de enrolamiento (que usa el usuario de role.json).
swarm_secure_acl_self_user() {
    local role_file="${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}" a
    [ -f "$role_file" ] || return 0
    [ "$(jq -r '(.role // "") + ":" + ((.redis_acl // false)|tostring)' "$role_file" 2>/dev/null)" = "child:true" ] || return 0
    [ -s "$(swarm_secure_self_key_file)" ] || return 0
    for a in "$@"; do case "$a" in asis:enroll:*) return 0 ;; esac; done
    local name; name="$(jq -r '.name // empty' "$role_file" 2>/dev/null)"
    _ss_valid_name "$name" && printf 'dev-%s' "$name"
}

_ss_acl_hash() { printf '%s' "$1" | _ss_sha256_hex; }

# Reglas del usuario de un device (Redis 6.0: sin restricción de canales).
swarm_secure_acl_rules() {
    local n="$1"
    printf '%s\n' reset on resetkeys \
        "~asis:worker:${n}" "~asis:worker:${n}:heartbeat" "~asis:ack:*" \
        "~asis:enroll:queue" "~asis:enroll:ack:${n}" "~asis:*:inbox:*" \
        -@all +ping +brpop +lpush +set +get +expire +ltrim +lrange +llen +publish +subscribe
}

# Parent: crea/actualiza el usuario ACL del device y persiste (ACL SAVE).
swarm_secure_acl_set_device() {
    local n="$1" kf pass host
    _ss_valid_name "$n" || { echo "bad device name" >&2; return 1; }
    kf="$(swarm_secure_device_key_file "$n")"
    pass="$(swarm_secure_acl_pass "$kf")" || { echo "no key for $n" >&2; return 1; }
    host="$(jq -r '.redis_host // .ip // "127.0.0.1"' "${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}" 2>/dev/null)"
    local -a rules
    mapfile -t rules < <(swarm_secure_acl_rules "$n")
    swarm_redis "$host" ACL SETUSER "dev-$n" "${rules[@]}" "#$(_ss_acl_hash "$pass")" >/dev/null || return 1
    unset pass
    swarm_redis "$host" ACL SAVE >/dev/null || return 1
    swarm_secure_audit "$n" "-" "acl" "set" "dev-$n"
}

swarm_secure_acl_del_device() {
    local n="$1" host
    _ss_valid_name "$n" || return 1
    host="$(jq -r '.redis_host // .ip // "127.0.0.1"' "${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}" 2>/dev/null)"
    swarm_redis "$host" ACL DELUSER "dev-$n" >/dev/null 2>&1 || true
    swarm_redis "$host" ACL SAVE >/dev/null 2>&1 || true
}

# Parent: usuarios para todos los devices con llave.
swarm_secure_acl_sync() {
    local f n ok=0 bad=0
    for f in "$SWARM_SECURE_DIR"/keys/*.key; do
        [ -e "$f" ] || continue
        n="$(basename "$f" .key)"
        if swarm_secure_acl_set_device "$n"; then ok=$((ok+1)); echo "  ✓ dev-$n"; else bad=$((bad+1)); echo "  ✗ dev-$n" >&2; fi
    done
    echo "$(hf_t "ACL users updated: $ok ok, $bad failed" "Usuarios ACL actualizados: $ok ok, $bad fallaron")"
    [ "$bad" -eq 0 ]
}

# Parent: genera el users.acl inicial (solo hashes, nunca contraseñas en claro)
# con una contraseña NUEVA para el parent (default) y otra para "enroll".
# Las contraseñas quedan en archivos 0600; la vieja compartida deja de servir.
swarm_secure_acl_init() {
    swarm_secure_init_dirs
    local out="$SWARM_SECURE_DIR/users.acl" pp ep
    pp="$SWARM_SECURE_DIR/redis.pass.next"
    ep="$SWARM_SECURE_DIR/redis-enroll.pass"
    [ -s "$pp" ] || _ss_rand_hex 32 | _ss_write_secret "$pp"
    [ -s "$ep" ] || _ss_rand_hex 32 | _ss_write_secret "$ep"
    {
        printf 'user default on #%s ~* +@all\n' "$(_ss_acl_hash "$(cat "$pp")")"
        printf 'user enroll on #%s resetkeys ~asis:enroll:queue ~asis:enroll:ack:* -@all +ping +lpush +brpop\n' "$(_ss_acl_hash "$(cat "$ep")")"
    } | _ss_write_secret "$out"
    echo "$(hf_t "Wrote $out (hashes only)." "Escribí $out (solo hashes).")"
    echo "$(hf_t "After installing it, activate the new parent password with: /swarm secure acl activate" "Después de instalarlo, activa la nueva contraseña del parent con: /swarm secure acl activate")"
}

# Parent: tras reiniciar Redis con el aclfile, la contraseña nueva pasa a ser
# redis.pass y se crean los usuarios de los devices.
swarm_secure_acl_activate() {
    local pp="$SWARM_SECURE_DIR/redis.pass.next" pf
    pf="$(swarm_redis_pass_file)"
    if [ -s "$pp" ]; then
        cp -p "$pf" "$pf.old" 2>/dev/null || true
        _ss_write_secret "$pf" < "$pp" && rm -f "$pp"
    fi
    swarm_secure_acl_sync
}

# Genera CA + certificado de servidor (SAN 127.0.0.1 + IP del swarm).
swarm_secure_tls_gen() {
    local ip="$1" d="$SWARM_SECURE_DIR/tls"
    ( umask 077; mkdir -p "$d" )
    [ -f "$d/ca.crt" ] && [ -f "$d/redis.crt" ] && return 0
    local ext="$d/san.ext"
    printf 'subjectAltName=IP:127.0.0.1,IP:%s\nextendedKeyUsage=serverAuth\n' "$ip" > "$ext"
    ( umask 077
      openssl genrsa -out "$d/ca.key" 3072 2>/dev/null &&
      openssl req -x509 -new -key "$d/ca.key" -sha256 -days 825 -subj "/CN=hiveflow-swarm-ca" -out "$d/ca.crt" 2>/dev/null &&
      openssl genrsa -out "$d/redis.key" 3072 2>/dev/null &&
      openssl req -new -key "$d/redis.key" -subj "/CN=hiveflow-swarm-redis" -out "$d/redis.csr" 2>/dev/null &&
      openssl x509 -req -in "$d/redis.csr" -CA "$d/ca.crt" -CAkey "$d/ca.key" -CAcreateserial \
          -days 825 -sha256 -extfile "$ext" -out "$d/redis.crt" 2>/dev/null ) || return 1
    chmod 644 "$d/ca.crt" "$d/redis.crt"
    rm -f "$d/redis.csr"
}

# /swarm secure redis-setup --ip <ip> [--tls]
# Genera requirepass fuerte (0600) y un include de redis.conf con
# protected-mode yes, bind solo a 127.0.0.1 + la IP dada y TLS opcional.
swarm_secure_redis_setup() {
    local ip="" tls=false
    while [ $# -gt 0 ]; do
        case "$1" in
            --ip)  ip="${2:-}"; shift 2 ;;
            --tls) tls=true; shift ;;
            *)     [ -z "$ip" ] && ip="$1"; shift ;;
        esac
    done
    if ! [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || [ "$ip" = "0.0.0.0" ]; then
        echo "$(hf_t "Give the Tailscale/LAN IP to bind (never 0.0.0.0): --ip <ip>" "Da la IP de Tailscale/LAN donde escuchar (nunca 0.0.0.0): --ip <ip>")" >&2
        return 1
    fi
    swarm_secure_init_dirs
    local pf
    pf="$(swarm_redis_pass_file)"
    if [ ! -s "$pf" ]; then
        _ss_rand_hex 32 | _ss_write_secret "$pf"
    fi
    local conf="$SWARM_SECURE_DIR/redis-swarm.conf"
    {
        echo "# Generado por hiveflow /swarm secure redis-setup — no editar a mano"
        echo "bind 127.0.0.1 $ip"
        echo "protected-mode yes"
        printf 'requirepass %s\n' "$(cat "$pf")"
        echo 'rename-command FLUSHALL ""'
        echo 'rename-command FLUSHDB ""'
        echo 'rename-command CONFIG ""'
        echo 'rename-command DEBUG ""'
        if $tls; then
            echo "port 0"
            echo "tls-port 6379"
            echo "tls-cert-file /etc/redis/hiveflow-swarm/redis.crt"
            echo "tls-key-file /etc/redis/hiveflow-swarm/redis.key"
            echo "tls-ca-cert-file /etc/redis/hiveflow-swarm/ca.crt"
            echo "tls-auth-clients no"
        fi
    } | _ss_write_secret "$conf"
    if $tls; then
        swarm_secure_tls_gen "$ip" || { echo "$(hf_t "TLS certificate generation failed (openssl)." "Falló la generación de certificados TLS (openssl).")" >&2; return 1; }
    fi
    local role_file="${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}"
    if [ -f "$role_file" ]; then
        local tmp
        tmp="$(jq --argjson tls "$tls" --arg ca "$SWARM_SECURE_DIR/tls/ca.crt" \
            '.redis_tls = $tls | if $tls then .redis_cacert = $ca else del(.redis_cacert) end' "$role_file")" \
            && printf '%s\n' "$tmp" | _ss_write_secret "$role_file"
    fi
    echo "$(hf_t "Redis password stored in $pf (0600). It is never printed." "Contraseña de Redis guardada en $pf (0600). No se imprime nunca.")"
    echo "$(hf_t "Apply it on this host (needs sudo):" "Aplícala en este host (requiere sudo):")"
    echo "  sudo install -d -m 750 -o redis -g redis /etc/redis/hiveflow-swarm"
    echo "  sudo install -m 640 -o redis -g redis $conf /etc/redis/hiveflow-swarm/swarm.conf"
    if $tls; then
        echo "  sudo install -m 640 -o redis -g redis $SWARM_SECURE_DIR/tls/redis.key $SWARM_SECURE_DIR/tls/redis.crt $SWARM_SECURE_DIR/tls/ca.crt /etc/redis/hiveflow-swarm/"
    fi
    echo "  grep -q hiveflow-swarm /etc/redis/redis.conf || echo 'include /etc/redis/hiveflow-swarm/swarm.conf' | sudo tee -a /etc/redis/redis.conf"
    echo "  sudo sed -i 's/^protected-mode no/protected-mode yes/' /etc/redis/redis.conf"
    echo "  sudo systemctl restart redis-server"
    if grep -qE '^[[:space:]]*protected-mode[[:space:]]+no' /etc/redis/redis.conf 2>/dev/null; then
        echo "$(hf_t "WARNING: /etc/redis/redis.conf has 'protected-mode no' — remove it." "AVISO: /etc/redis/redis.conf tiene 'protected-mode no' — quítalo.")" >&2
    fi
    echo "$(hf_t "Children get the password over SSH (/swarm bootstrap children) or with --redis-pass-file." "Los hijos reciben la contraseña por SSH (/swarm bootstrap children) o con --redis-pass-file.")"
    $tls && echo "$(hf_t "Children also need $SWARM_SECURE_DIR/tls/ca.crt (copied by bootstrap)." "Los hijos también necesitan $SWARM_SECURE_DIR/tls/ca.crt (lo copia bootstrap).")"
    return 0
}

# Aplica el include generado por redis-setup (usa sudo; solo lo llama el wizard,
# que ya administra Redis con sudo). Nunca pone protected-mode no.
swarm_secure_redis_apply() {
    local conf="$SWARM_SECURE_DIR/redis-swarm.conf" rc="/etc/redis/redis.conf" d="/etc/redis/hiveflow-swarm"
    [ -s "$conf" ] || return 1
    [ -f "$rc" ] || return 1
    sudo install -d -m 750 -o redis -g redis "$d" 2>/dev/null || sudo install -d -m 750 "$d" || return 1
    sudo install -m 640 -o redis -g redis "$conf" "$d/swarm.conf" 2>/dev/null || sudo install -m 640 "$conf" "$d/swarm.conf" || return 1
    if [ -f "$SWARM_SECURE_DIR/tls/redis.crt" ] && grep -q '^tls-port' "$conf"; then
        sudo install -m 640 -o redis -g redis "$SWARM_SECURE_DIR/tls/redis.key" "$SWARM_SECURE_DIR/tls/redis.crt" "$SWARM_SECURE_DIR/tls/ca.crt" "$d/" || return 1
    fi
    sudo grep -q 'hiveflow-swarm/swarm.conf' "$rc" || echo "include $d/swarm.conf" | sudo tee -a "$rc" >/dev/null
    sudo sed -i 's/^protected-mode no/protected-mode yes/' "$rc"
    sudo systemctl restart redis-server
}

# ─── tareas firmadas ──────────────────────────────────────────

_ss_task_canonical() {
    local env="$1" args_hash
    args_hash="$(printf '%s' "$env" | jq -cS '.args // {}' | _ss_sha256_hex)"
    printf '%s' "$env" | jq -j --arg ah "$args_hash" \
        '"hfswarm-task-v1\n\(.id)\n\(.device)\n\(.type)\n\(.ts)\n\(.nonce)\n\($ah)"'
}

swarm_secure_device_key_file() { printf '%s' "$SWARM_SECURE_DIR/keys/$1.key"; }
swarm_secure_self_key_file()   { printf '%s' "$SWARM_SECURE_DIR/device.key"; }

# swarm_secure_sign_task <device> <type> <args_json> [key_file] → envelope JSON
swarm_secure_sign_task() {
    local device="$1" type="$2" args="${3:-}" kf="${4:-}"
    [ -z "$args" ] && args='{}'
    _ss_word_in "$type" "$SWARM_SECURE_TASK_TYPES" || { echo "unknown task type: $type" >&2; return 1; }
    printf '%s' "$args" | jq -e 'type == "object"' >/dev/null 2>&1 || { echo "args must be a JSON object" >&2; return 1; }
    [ -z "$kf" ] && kf="$(swarm_secure_device_key_file "$device")"
    [ -r "$kf" ] || { echo "no key for device '$device' (enroll it first)" >&2; return 1; }
    local ts nonce id env sig
    ts="$(_ss_now)"; nonce="$(_ss_rand_hex 16)"; id="t${ts}-$(_ss_rand_hex 4)"
    env="$(jq -nc --arg id "$id" --arg d "$device" --arg t "$type" --argjson a "$args" \
                  --arg n "$nonce" --argjson ts "$ts" \
        '{v:1, id:$id, device:$d, type:$t, args:$a, nonce:$n, ts:$ts}')"
    sig="$(_ss_task_canonical "$env" | swarm_secure_hmac "$(cat "$kf")")"
    printf '%s' "$env" | jq -c --arg s "$sig" '. + {sig:$s}'
}

_ss_reject() { SS_REJECT_REASON="$1"; return 1; }

# swarm_secure_verify_task <envelope> <self_name> [key_file]
# 0 = aceptada (y nonce registrado). 1 = rechazada; motivo en SS_REJECT_REASON.
swarm_secure_verify_task() {
    local env="$1" self="$2" kf="${3:-}"
    SS_REJECT_REASON=""
    [ -z "$kf" ] && kf="$(swarm_secure_self_key_file)"
    printf '%s' "$env" | jq -e 'type == "object"' >/dev/null 2>&1 || { _ss_reject "malformed message"; return 1; }
    local v id device type ts nonce sig
    v="$(printf '%s' "$env"      | jq -r '.v // empty | tostring')"
    id="$(printf '%s' "$env"     | jq -r '.id // empty | tostring')"
    device="$(printf '%s' "$env" | jq -r '.device // empty | tostring')"
    type="$(printf '%s' "$env"   | jq -r '.type // empty | tostring')"
    ts="$(printf '%s' "$env"     | jq -r '.ts // empty | tostring')"
    nonce="$(printf '%s' "$env"  | jq -r '.nonce // empty | tostring')"
    sig="$(printf '%s' "$env"    | jq -r '.sig // empty | tostring')"
    [ "$v" = 1 ] || { _ss_reject "unsupported or unsigned message (v=$v)"; return 1; }
    [[ "$id" =~ ^[A-Za-z0-9._:-]{1,64}$ ]] || { _ss_reject "bad id"; return 1; }
    [ "$device" = "$self" ] || { _ss_reject "task addressed to another device"; return 1; }
    [[ "$type" =~ ^[a-z_]{1,32}$ ]] || { _ss_reject "bad type"; return 1; }
    [[ "$ts" =~ ^[0-9]{1,12}$ ]] || { _ss_reject "bad timestamp"; return 1; }
    [[ "$nonce" =~ ^[0-9a-f]{32}$ ]] || { _ss_reject "bad nonce"; return 1; }
    [[ "$sig" =~ ^[0-9a-f]{64}$ ]] || { _ss_reject "missing signature"; return 1; }
    printf '%s' "$env" | jq -e '(.args // {}) | type == "object"' >/dev/null 2>&1 || { _ss_reject "args must be an object"; return 1; }
    local now skew
    now="$(_ss_now)"; skew=$(( now - ts )); (( skew < 0 )) && skew=$(( -skew ))
    (( skew <= SWARM_SECURE_MAX_SKEW )) || { _ss_reject "stale task (skew ${skew}s)"; return 1; }
    [ -r "$kf" ] || { _ss_reject "no device key (device not enrolled with signing)"; return 1; }
    local expect
    expect="$(_ss_task_canonical "$env" | swarm_secure_hmac "$(cat "$kf")")"
    _ss_eq "$expect" "$sig" || { _ss_reject "bad signature"; return 1; }
    # Replay: solo se registra el nonce tras validar la firma (no envenenable).
    local cache="$SWARM_SECURE_DIR/nonces.$self"
    ( umask 077; mkdir -p "$SWARM_SECURE_DIR"; touch "$cache" )
    if grep -q " ${nonce}\$" "$cache" 2>/dev/null; then
        _ss_reject "replayed nonce"; return 1
    fi
    local min=$(( now - 2 * SWARM_SECURE_MAX_SKEW ))
    { awk -v m="$min" '$1 >= m' "$cache" 2>/dev/null; printf '%s %s\n' "$now" "$nonce"; } > "$cache.tmp.$$" \
        && mv -f "$cache.tmp.$$" "$cache"
    chmod 600 "$cache" 2>/dev/null || true
    return 0
}

# ─── validación de tareas tipadas (deny-by-default) ───────────

swarm_secure_work_base() { printf '%s' "${HF_SWARM_WORK_BASE:-$HOME/asis-swarm}"; }

_ss_valid_name() { [[ "$1" =~ ^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$ ]]; }
_ss_valid_ref() {
    local r="$1"
    [[ "$r" =~ ^[A-Za-z0-9_][A-Za-z0-9._/-]{0,199}$ ]] || return 1
    [[ "$r" == *..* || "$r" == *//* || "$r" == *.lock || "$r" == */ ]] && return 1
    return 0
}
_ss_valid_repo_url() {
    local u="$1"
    [[ "$u" =~ ^(https://|ssh://|git@)[A-Za-z0-9@._:/~+-]{3,}$ ]] && (( ${#u} <= 300 )) || return 1
    [[ "$u" == *..* ]] && return 1
    return 0
}

# Ruta absoluta, sin componentes '..', dentro de la base (también resolviendo symlinks).
_ss_path_under() {
    local p="$1" base="$2"
    [[ "$p" == /* ]] || return 1
    [[ "/$p/" == */../* || "/$p/" == */./* ]] && return 1
    [[ "$p" =~ ^[A-Za-z0-9._/~+-]+$ ]] && (( ${#p} <= 400 )) || return 1
    local rbase
    rbase="$(cd "$base" 2>/dev/null && pwd -P)" || rbase="$base"
    case "$p/" in "$base"/*|"$rbase"/*) ;; *) return 1 ;; esac
    [ "${p%/}" = "${base%/}" ] && return 1
    if [ -e "$p" ]; then
        local rp
        rp="$(cd "$p" 2>/dev/null && pwd -P)" || return 1
        case "$rp/" in "$rbase"/*) ;; *) return 1 ;; esac
    fi
    return 0
}

_ss_arg() { printf '%s' "$1" | jq -r --arg k "$2" '.args[$k] // empty | if type == "string" then . else tojson end'; }

# swarm_secure_validate_task <envelope>  → 0 si el tipo está permitido y los args son válidos.
swarm_secure_validate_task() {
    local env="$1" type base
    SS_REJECT_REASON=""
    type="$(printf '%s' "$env" | jq -r '.type')"
    base="$(swarm_secure_work_base)"
    _ss_word_in "$type" "$SWARM_SECURE_TASK_TYPES" || { _ss_reject "unknown task type: $type"; return 1; }
    local allowed
    allowed="$(swarm_secure_policy_get allowed_types "")"
    if [ -n "$allowed" ] && [ "$allowed" != "null" ]; then
        printf '%s' "$allowed" | jq -e --arg t "$type" 'type == "array" and index($t) != null' >/dev/null 2>&1 \
            || { _ss_reject "task type '$type' not in local allowed_types"; return 1; }
    fi
    # Solo se admiten las claves conocidas de cada tipo.
    local keys
    case "$type" in
        ping|status)     keys='[]' ;;
        git_pull)        keys='["dir","remote","branch"]' ;;
        run_tests)       keys='["dir","preset"]' ;;
        worktree_create) keys='["repo","branch","dir","project"]' ;;
        claude_task|claude_start) keys='["session","worktree","task","tool"]' ;;
        claude_stop|claude_logs)  keys='["session"]' ;;
        shell)           keys='["cmd"]' ;;
    esac
    printf '%s' "$env" | jq -e --argjson k "$keys" '((.args // {}) | keys) - $k | length == 0' >/dev/null 2>&1 \
        || { _ss_reject "unexpected arguments for $type"; return 1; }
    case "$type" in
        ping|status) ;;
        git_pull)
            local dir remote branch
            dir="$(_ss_arg "$env" dir)"; remote="$(_ss_arg "$env" remote)"; branch="$(_ss_arg "$env" branch)"
            _ss_path_under "$dir" "$base" || { _ss_reject "dir must be inside $base"; return 1; }
            [ -z "$remote" ] || _ss_valid_name "$remote" || { _ss_reject "bad remote"; return 1; }
            [ -z "$branch" ] || _ss_valid_ref "$branch" || { _ss_reject "bad branch"; return 1; }
            ;;
        run_tests)
            local dir preset
            dir="$(_ss_arg "$env" dir)"; preset="$(_ss_arg "$env" preset)"
            _ss_path_under "$dir" "$base" || { _ss_reject "dir must be inside $base"; return 1; }
            _ss_word_in "$preset" "$SWARM_SECURE_TEST_PRESETS" || { _ss_reject "preset must be one of: $SWARM_SECURE_TEST_PRESETS"; return 1; }
            ;;
        worktree_create)
            local repo branch dir project
            repo="$(_ss_arg "$env" repo)"; branch="$(_ss_arg "$env" branch)"
            dir="$(_ss_arg "$env" dir)"; project="$(_ss_arg "$env" project)"
            _ss_valid_repo_url "$repo" || { _ss_reject "bad repo url"; return 1; }
            _ss_valid_ref "$branch" || { _ss_reject "bad branch"; return 1; }
            _ss_valid_name "$project" || { _ss_reject "bad project"; return 1; }
            _ss_path_under "$dir" "$base/$project" || { _ss_reject "dir must be inside $base/$project"; return 1; }
            ;;
        claude_task|claude_start)
            local session wt task tool
            session="$(_ss_arg "$env" session)"; wt="$(_ss_arg "$env" worktree)"
            task="$(_ss_arg "$env" task)"; tool="$(_ss_arg "$env" tool)"
            [ -z "$tool" ] && tool=claude
            _ss_valid_name "$session" || { _ss_reject "bad session"; return 1; }
            _ss_path_under "$wt" "$base" || { _ss_reject "worktree must be inside $base"; return 1; }
            _ss_word_in "$tool" "$SWARM_SECURE_TOOLS" || { _ss_reject "tool not allowed: $tool"; return 1; }
            [ -n "$task" ] && (( ${#task} <= 20000 )) || { _ss_reject "task text empty or too long"; return 1; }
            ;;
        claude_stop|claude_logs)
            _ss_valid_name "$(_ss_arg "$env" session)" || { _ss_reject "bad session"; return 1; }
            ;;
        shell)
            swarm_secure_shell_allowed || { _ss_reject "shell disabled by local policy (allow_shell=false)"; return 1; }
            local cmd
            cmd="$(_ss_arg "$env" cmd)"
            [ -n "$cmd" ] && (( ${#cmd} <= 8000 )) || { _ss_reject "empty or too long shell command"; return 1; }
            ;;
    esac
    return 0
}

# Comando fijo para cada preset de run_tests (nada de texto libre).
swarm_secure_test_cmd() {
    case "$1" in
        npm)    echo "npm test --silent" ;;
        pnpm)   echo "pnpm test" ;;
        yarn)   echo "yarn test" ;;
        pytest) echo "python3 -m pytest -q" ;;
        cargo)  echo "cargo test --quiet" ;;
        go)     echo "go test ./..." ;;
        make)   echo "make test" ;;
    esac
}

# ─── acks firmados ────────────────────────────────────────────

_ss_ack_canonical() {
    local ack="$1" oh
    oh="$(printf '%s' "$ack" | jq -j '.output // ""' | _ss_sha256_hex)"
    printf '%s' "$ack" | jq -j --arg oh "$oh" '"hfswarm-ack-v1\n\(.id)\n\(.device)\n\(.status)\n\(.ts)\n\($oh)"'
}

swarm_secure_sign_ack() {
    local kf="$1" device="$2" id="$3" status="$4" output="$5"
    local ack
    ack="$(jq -nc --arg id "$id" --arg d "$device" --arg s "$status" --arg o "$output" --argjson ts "$(_ss_now)" \
        '{v:1, id:$id, device:$d, status:$s, output:$o, ts:$ts}')"
    if [ -r "$kf" ]; then
        local sig
        sig="$(_ss_ack_canonical "$ack" | swarm_secure_hmac "$(cat "$kf")")"
        ack="$(printf '%s' "$ack" | jq -c --arg s "$sig" '. + {sig:$s}')"
    fi
    printf '%s' "$ack"
}

swarm_secure_verify_ack() {
    local kf="$1" ack="$2" sig expect
    sig="$(printf '%s' "$ack" | jq -r '.sig // empty' 2>/dev/null)"
    [ -n "$sig" ] && [ -r "$kf" ] || return 1
    expect="$(_ss_ack_canonical "$ack" | swarm_secure_hmac "$(cat "$kf")")"
    _ss_eq "$expect" "$sig"
}

# ─── envío de tareas (parent) ─────────────────────────────────

# swarm_secure_send_task <device> <type> [args_json] [--wait <s>]
swarm_secure_send_task() {
    local device="${1:-}" type="${2:-}"; shift 2 2>/dev/null || true
    local args='{}' wait=30
    while [ $# -gt 0 ]; do
        case "$1" in
            --wait) wait="${2:-30}"; shift 2 ;;
            *)      args="$1"; shift ;;
        esac
    done
    if [ -z "$device" ] || [ -z "$type" ]; then
        echo "$(hf_t "Usage: /swarm secure send <device> <type> ['{json args}'] [--wait s]" "Uso: /swarm secure send <device> <tipo> ['{args json}'] [--wait s]")" >&2
        return 1
    fi
    _ss_valid_name "$device" || { echo "bad device name" >&2; return 1; }
    local env id kf host
    kf="$(swarm_secure_device_key_file "$device")"
    env="$(swarm_secure_sign_task "$device" "$type" "$args" "$kf")" || return 1
    id="$(printf '%s' "$env" | jq -r '.id')"
    host="$(jq -r '.redis_host // .ip // "127.0.0.1"' "${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}" 2>/dev/null)"
    swarm_secure_audit "$device" "$id" "$type" "sent" "" "$(jq -nc --arg h "$(printf '%s' "$env" | jq -cS '.args' | _ss_sha256_hex)" '{args_sha256:$h}')"
    swarm_redis "$host" LPUSH "asis:worker:${device}" "$env" >/dev/null || { echo "LPUSH failed" >&2; return 1; }
    [ "$wait" = 0 ] && { echo "$id"; return 0; }
    local ack
    ack="$(swarm_redis "$host" BRPOP "asis:ack:${id}" "$wait" 2>/dev/null | tail -1)"
    [ -z "$ack" ] && { echo "$(hf_t "No ack within ${wait}s (id=$id)" "Sin ack en ${wait}s (id=$id)")" >&2; return 2; }
    if ! swarm_secure_verify_ack "$kf" "$ack"; then
        swarm_secure_audit "$device" "$id" "$type" "ack_rejected" "bad ack signature"
        echo "$(hf_t "Ack signature invalid — ignored." "Firma del ack inválida — ignorado.")" >&2
        return 3
    fi
    printf '%s\n' "$ack" | jq -r '"[\(.status)] \(.output)"'
    [ "$(printf '%s' "$ack" | jq -r '.status')" = ok ]
}

# ─── enrolamiento con secreto por device ──────────────────────

_ss_token_key() { printf '%s' "$1" | _ss_sha256_hex; }

swarm_secure_enroll_keypair() {
    local k="$SWARM_SECURE_DIR/enroll_key.pem" p="$SWARM_SECURE_DIR/enroll_pub.pem"
    swarm_secure_init_dirs
    if [ ! -s "$k" ]; then
        ( umask 077; openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out "$k" 2>/dev/null ) || return 1
        openssl pkey -in "$k" -pubout -out "$p" 2>/dev/null || return 1
    fi
    cat "$p"
}

_ss_enroll_canonical() {
    printf '%s' "$1" | jq -j --arg ph "$(printf '%s' "$1" | jq -j '.pubkey' | _ss_sha256_hex)" \
        '"hfswarm-enroll-v1\n\(.name)\n\(.ip)\n\(.ts)\n\(.nonce)\n\($ph)"'
}

# Child: arma la solicitud (sin el token en claro: solo una prueba HMAC).
swarm_secure_enroll_request() {
    local base_json="$1" token="$2" pub req proof
    pub="$(swarm_secure_enroll_keypair)" || return 1
    req="$(printf '%s' "$base_json" | jq -c --arg pub "$pub" --arg n "$(_ss_rand_hex 16)" --argjson ts "$(_ss_now)" \
        'del(.token) + {v:1, pubkey:$pub, nonce:$n, ts:$ts}')"
    proof="$(_ss_enroll_canonical "$req" | swarm_secure_hmac "$(_ss_token_key "$token")")"
    printf '%s' "$req" | jq -c --arg p "$proof" '. + {proof:$p}'
}

# Parent: valida la prueba del token y la frescura.
swarm_secure_enroll_verify() {
    local req="$1" token="$2" ts proof expect now skew
    SS_REJECT_REASON=""
    [ "$(printf '%s' "$req" | jq -r '.v // empty' 2>/dev/null)" = 1 ] || { _ss_reject "legacy enrollment (update hiveflow on the child)"; return 1; }
    _ss_valid_name "$(printf '%s' "$req" | jq -r '.name // empty')" || { _ss_reject "bad name"; return 1; }
    printf '%s' "$req" | jq -r '.pubkey // empty' | grep -q 'BEGIN PUBLIC KEY' || { _ss_reject "missing public key"; return 1; }
    ts="$(printf '%s' "$req" | jq -r '.ts // 0')"
    [[ "$ts" =~ ^[0-9]+$ ]] || { _ss_reject "bad timestamp"; return 1; }
    now="$(_ss_now)"; skew=$(( now - ts )); (( skew < 0 )) && skew=$(( -skew ))
    (( skew <= SWARM_SECURE_MAX_SKEW * 12 )) || { _ss_reject "stale enrollment request"; return 1; }
    proof="$(printf '%s' "$req" | jq -r '.proof // empty')"
    expect="$(_ss_enroll_canonical "$req" | swarm_secure_hmac "$(_ss_token_key "$token")")"
    _ss_eq "$expect" "$proof" || { _ss_reject "invalid token"; return 1; }
    return 0
}

swarm_secure_pubkey_fp() { printf '%s' "$1" | _ss_sha256_hex | cut -c1-16; }

# Parent: genera el secreto del device, lo guarda 0600 y devuelve el ack con el
# secreto cifrado a la llave pública del hijo.
swarm_secure_enroll_issue() {
    local req="$1" token="$2" name pub nonce tmpd secret enc proof
    name="$(printf '%s' "$req" | jq -r '.name')"
    pub="$(printf '%s' "$req" | jq -r '.pubkey')"
    nonce="$(printf '%s' "$req" | jq -r '.nonce')"
    swarm_secure_init_dirs
    tmpd="$(mktemp -d)"
    printf '%s\n' "$pub" > "$tmpd/pub.pem"
    secret="$(_ss_rand_hex 32)"
    enc="$(printf '%s' "$secret" | openssl pkeyutl -encrypt -pubin -inkey "$tmpd/pub.pem" \
            -pkeyopt rsa_padding_mode:oaep -pkeyopt rsa_oaep_md:sha256 2>/dev/null | base64 | tr -d '\n')"
    rm -rf "$tmpd"
    [ -n "$enc" ] || { unset secret; return 1; }
    printf '%s' "$secret" | _ss_write_secret "$(swarm_secure_device_key_file "$name")"
    unset secret
    # Usuario ACL propio (si Redis tiene aclfile; si no, no pasa nada).
    swarm_secure_acl_set_device "$name" >/dev/null 2>&1 || true
    proof="$(printf 'hfswarm-enroll-ack-v1\n%s\n%s\n%s' "$name" "$nonce" "$(printf '%s' "$enc" | _ss_sha256_hex)" \
        | swarm_secure_hmac "$(_ss_token_key "$token")")"
    jq -nc --arg e "$enc" --arg p "$proof" --arg fp "$(swarm_secure_pubkey_fp "$pub")" \
        '{status:"ok", v:1, enc_key:$e, key_fp:$fp, proof:$p}'
}

# Child: verifica el ack y descifra el secreto a device.key (0600).
swarm_secure_enroll_accept_ack() {
    local ack="$1" token="$2" name="$3" nonce="$4" enc proof expect secret
    enc="$(printf '%s' "$ack" | jq -r '.enc_key // empty')"
    proof="$(printf '%s' "$ack" | jq -r '.proof // empty')"
    [ -n "$enc" ] && [ -n "$proof" ] || { _ss_reject "ack without key"; return 1; }
    expect="$(printf 'hfswarm-enroll-ack-v1\n%s\n%s\n%s' "$name" "$nonce" "$(printf '%s' "$enc" | _ss_sha256_hex)" \
        | swarm_secure_hmac "$(_ss_token_key "$token")")"
    _ss_eq "$expect" "$proof" || { _ss_reject "ack proof invalid"; return 1; }
    secret="$(printf '%s' "$enc" | base64 -d 2>/dev/null | openssl pkeyutl -decrypt -inkey "$SWARM_SECURE_DIR/enroll_key.pem" \
        -pkeyopt rsa_padding_mode:oaep -pkeyopt rsa_oaep_md:sha256 2>/dev/null)"
    [[ "$secret" =~ ^[0-9a-f]{64}$ ]] || { _ss_reject "could not decrypt device key"; return 1; }
    printf '%s' "$secret" | _ss_write_secret "$(swarm_secure_self_key_file)"
    unset secret
    return 0
}

# ─── CLI: /swarm secure ───────────────────────────────────────

swarm_secure_help() {
    cat <<EOF
/swarm secure  -  $(hf_t "swarm security (deny-by-default)" "seguridad del swarm (deny-by-default)")

  redis-setup --ip <ip> [--tls]     (parent) $(hf_t "requirepass + protected-mode + bind (+TLS)" "requirepass + protected-mode + bind (+TLS)")
  send <device> <type> ['{args}']   (parent) $(hf_t "send a signed task" "enviar una tarea firmada")
  acl init|activate|sync|set <dev>  (parent) $(hf_t "one Redis ACL user per device" "un usuario ACL de Redis por device")
  rekey <device>                    (parent) $(hf_t "revoke the device key (re-enroll needed)" "revocar la llave del device (requiere re-enrolar)")
  policy [show]                     (child)  $(hf_t "show local policy" "ver política local")
  policy set allow_shell|claude_dangerous true|false
  audit [device] [N]                $(hf_t "last N audit entries" "últimas N entradas de auditoría")
  status                            $(hf_t "what is configured (never prints secrets)" "qué está configurado (nunca imprime secretos)")

  $(hf_t "Task types:" "Tipos de tarea:") $SWARM_SECURE_TASK_TYPES
EOF
}

swarm_secure_status() {
    local pf; pf="$(swarm_redis_pass_file)"
    echo "redis password: $([ -s "$pf" ] && echo "present ($pf)" || echo missing)"
    echo "redis tls:      $(jq -r '.redis_tls // false' "${SWARM_ROLE_FILE:-$SWARM_DIR/role.json}" 2>/dev/null)"
    echo "device key:     $([ -s "$(swarm_secure_self_key_file)" ] && echo present || echo missing)"
    echo "enrolled keys:  $(ls "$SWARM_SECURE_DIR/keys" 2>/dev/null | sed 's/\.key$//' | tr '\n' ' ')"
    echo "allow_shell:    $(swarm_secure_policy_get allow_shell false)"
    echo "claude flags:   $(swarm_secure_claude_auto_flag)"
}

swarm_secure_cmd() {
    local sub="${1:-}"; shift || true
    case "$sub" in
        redis-setup) swarm_secure_redis_setup "$@" ;;
        send)        swarm_secure_send_task "$@" ;;
        rekey)
            _ss_valid_name "${1:-}" || { echo "usage: rekey <device>" >&2; return 1; }
            rm -f "$(swarm_secure_device_key_file "$1")"
            swarm_secure_acl_del_device "$1"
            swarm_secure_audit "$1" "-" "rekey" "revoked" "operator"
            echo "$(hf_t "Key revoked. Re-enroll '$1' with: /swarm enroll register (on the child)" "Llave revocada. Re-enrola '$1' con: /swarm enroll register (en el hijo)")" ;;
        policy)
            case "${1:-show}" in
                show) [ -f "$SWARM_POLICY_FILE" ] && jq . "$SWARM_POLICY_FILE" || echo '{"allow_shell": false, "claude_dangerous": false}' ;;
                set)  swarm_secure_policy_set "${2:-}" "${3:-}" ;;
                *)    swarm_secure_help; return 1 ;;
            esac ;;
        audit)
            local dev="${1:-}" n="${2:-50}"
            if [ -n "$dev" ]; then tail -n "$n" "$SWARM_AUDIT_DIR/$dev.log" 2>/dev/null
            else tail -n "$n" "$SWARM_AUDIT_DIR"/*.log 2>/dev/null; fi ;;
        acl)
            case "${1:-}" in
                init)     swarm_secure_acl_init ;;
                activate) swarm_secure_acl_activate ;;
                sync)     swarm_secure_acl_sync ;;
                set)      swarm_secure_acl_set_device "${2:-}" ;;
                *) echo "usage: /swarm secure acl init|activate|sync|set <device>" >&2; return 1 ;;
            esac ;;
        status) swarm_secure_status ;;
        ""|help|-h|--help) swarm_secure_help ;;
        *) swarm_secure_help; return 1 ;;
    esac
}
