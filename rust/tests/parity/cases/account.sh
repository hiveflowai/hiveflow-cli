#!/usr/bin/env bash
# Parity cases bash ↔ Rust for the account group: agents, memory/soul, feed, ideas,
# goals, proactive, mail, blurb, swarm (engine passthrough). Fixtures in account/.
#   rust/tests/parity/cases/account.sh [filter]
# Needs a built binary (cargo build). Nothing here touches the network, the real
# config or real hardware: the harness uses temp dirs and a fake backend.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
run="$here/../run_case.sh"
fx="$here/account"
R="$fx/rules.json"; C="$fx/config.json"; N="$fx/noauth.json"
A=aaaaaaaaaaaaaaaaaa0b1c2d
# The update checks are off in both CLIs (bash honors these two, not HIVEFLOW_NO_UPDATE)
export HIVEFLOW_NO_AUTO_UPDATE=1 HIVEFLOW_NO_UPDATE_CHECK=1 TZ=Europe/Madrid
# Never a real Blurb bridge or board
export HIVEFLOW_BLURB_URL=http://127.0.0.1:1
filter="${1:-}"
pass=0; fail=0; failed=()
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
c() { # c <name> [stdin] -- args…   (stdin: text fed to both CLIs)
  local name="$1"; shift
  local input=""; if [ "$1" != "--" ]; then input="$1"; shift; fi
  shift
  [ -n "$filter" ] && case "$name" in *"$filter"*) ;; *) return 0 ;; esac
  local rules="$R" cfg="$C"
  [ -n "${CASE_CFG:-}" ] && cfg="$CASE_CFG"
  if [ -n "$input" ]; then printf '%s\n' "$input" > "$tmp/stdin"; export STDIN_FILE="$tmp/stdin"; else unset STDIN_FILE; fi
  if "$run" "account-$name" "$rules" "$cfg" -- "$@"; then pass=$((pass+1)); else fail=$((fail+1)); failed+=("$name"); fi
}

# ── agents ──
c agents-list -- agents
c agents-ls -- agents ls
c agents-help -- agents help
c agents-unknown -- agents nobody
c agents-session-back "/back" -- agents Abeja
# Only a missing attachment: a real one would launch the browser, and bash never finds
# it anyway (HF_AG_URLS is filled in a pipeline subshell; see groups/account.md).
c agents-session-open "/open 7
/back" -- agents abeja
c agents-session-tabs "/ideas
/goals --done
/mail trust
/feed \"x
/back" -- agents Abeja

# ── memory / soul ──
c memory-list -- memory
c memory-soul -- memory --soul
c soul-list -- soul
c memory-json -- memory list --json
c memory-agent -- memory --agent Abeja
c memory-agent-soul -- memory --soul --agent abeja
c memory-agent-suffix -- memory --agent=0b1c2d
c memory-agent-unknown -- memory --agent nobody
HIVEFLOW_ORG_ID=org9 c memory-org -- memory
c memory-add -- memory add Likes green tea
c memory-add-agent -- memory add "Owns a bakery" --agent Abeja
c memory-add-soul-400 -- memory add "Be formal" --soul --agent Abeja
c memory-add-empty -- memory add
c memory-edit -- memory edit f00001 "Prefers English"
c memory-edit-404 -- memory edit zzzzzz x
c memory-rm-y -- memory rm f00001 -y
c memory-rm-agent -- memory rm f00004 --agent Abeja -y
c memory-rm-confirm "y" -- memory rm f00001
c memory-rm-cancel "n" -- memory rm f00001
c memory-mode -- memory mode Abeja
c memory-mode-set -- memory mode Abeja --soul own --memory shared
c memory-mode-agentflag -- memory mode --agent Abeja --memory own
c memory-mode-bad -- memory mode Abeja --soul mine
c memory-mode-none -- memory mode
c memory-help -- memory help
c memory-unknown -- memory frobnicate
HIVEFLOW_LANG=es c memory-es -- memory --agent Abeja
HIVEFLOW_LANG=es c goals-es -- goals Abeja
HIVEFLOW_LANG=es c mail-es -- mail Abeja
HIVEFLOW_LANG=es c feed-es -- feed Abeja
HIVEFLOW_LANG=es c ideas-es -- ideas Abeja
HIVEFLOW_LANG=es c proactive-es -- proactive Abeja
HIVEFLOW_LANG=es c agents-es -- agents
CASE_CFG="$N" c memory-noauth -- memory

# ── feed ──
c feed-list -- feed Abeja
c feed-limit -- feed Abeja --limit 5
c feed-json -- feed Abeja --json
c feed-badlimit -- feed Abeja --limit x
c feed-pin -- feed Abeja --pin 000001
c feed-unpin -- feed Abeja --unpin p0002
c feed-ambiguous -- feed Abeja --pin p000
c feed-unknown -- feed Abeja --rm zzzzzz
c feed-rm-y -- feed Abeja --rm 000001 -y
c feed-rm-cancel "n" -- feed Abeja --rm 000001
c feed-noid -- feed Abeja --pin
c feed-extra -- feed Abeja extra
c feed-help -- feed --help
c feed-noagent -- feed

# ── ideas ──
c ideas-list -- ideas Abeja
c ideas-all -- ideas Abeja --all
c ideas-dismissed -- ideas Abeja --dismissed
c ideas-json -- ideas Abeja --json
c ideas-accept -- ideas Abeja accept abc123 do it Monday
c ideas-accept-noid -- ideas Abeja accept
c ideas-dismiss -- ideas Abeja dismiss 111111
c ideas-think -- ideas Abeja think
c ideas-unknown -- ideas Abeja frobnicate
c ideas-help -- ideas help

# ── goals ──
c goals-list -- goals Abeja
c goals-done-list -- goals Abeja --done
c goals-all-json -- goals Abeja --all --json
c goals-add -- goals Abeja add Learn French --note "B1 by summer" --category learning --due 2027-06-01 --plan
c goals-add-title -- goals Abeja add --title "Read more"
c goals-add-badcat -- goals Abeja add X --category money2
c goals-add-baddue -- goals Abeja add X --due tomorrow
c goals-done -- goals Abeja done d00001
c goals-drop -- goals Abeja drop d00001
c goals-edit -- goals Abeja edit d00001 --title "Open the store" --note "Photos" --due none
c goals-edit-none -- goals Abeja edit d00001
c goals-noid -- goals Abeja rm
c goals-rm-y -- goals Abeja rm d00002 -y
c goals-rm-confirm "s" -- goals Abeja rm d00002
c goals-404 -- goals Abeja done zzzzzz
c goals-help -- goals help

# ── proactive ──
c proactive-show -- proactive Abeja
c proactive-off-hour -- proactive Abeja off --hour 07
c proactive-on -- proactive Abeja on
c proactive-badhour -- proactive Abeja --hour 24
c proactive-extra -- proactive Abeja on what
c proactive-help -- proactive help

# ── mail ──
c mail-list -- mail Abeja
c mail-sent -- mail Abeja --sent --limit 5
c mail-unread-before -- mail Abeja --unread --before "a b"
c mail-json -- mail Abeja --json
c mail-read -- mail Abeja read a00001
c mail-read-json -- mail Abeja read --json a00001
c mail-read-ambiguous -- mail Abeja read 0000
c mail-read-unknown -- mail Abeja read zzzzzz
c mail-send -- mail Abeja send --to a@b.co --to c@d.co --cc e@f.co --subject Hello --body "Hi there"
c mail-send-stdin "Line one
Line two" -- mail Abeja send --to a@b.co --subject S
c mail-send-notext -- mail Abeja send --to a@b.co --subject S
c mail-reply-all -- mail Abeja reply a00001 --all "Thanks, paid"
c mail-unread -- mail Abeja unread a00001
c mail-rm-y -- mail Abeja rm a00002 -y
c mail-rm-cancel "n" -- mail Abeja rm a00002
c mail-setup-existing -- mail Abeja setup
c mail-setup-other -- mail Abeja setup other -y
c mail-on -- mail Abeja on
c mail-off -- mail Abeja off
c mail-wake-all -- mail Abeja wake all
c mail-wake-bad -- mail Abeja wake maybe
c mail-trust -- mail Abeja trust
c mail-trust-add-code -- mail Abeja trust add qa@example.com --code 123456
c mail-trust-add-stdin "123456" -- mail Abeja trust add qa@example.com
c mail-trust-add-nocode -- mail Abeja trust add qa@example.com
c mail-trust-verify-bad -- mail Abeja trust verify qa@example.com 12
c mail-trust-rm -- mail Abeja trust rm pa+x@example.com
c mail-trust-bad -- mail Abeja trust add notanemail
c mail-help -- mail help
c mail-unknown -- mail Abeja frobnicate
c mail-noagent -- mail

# ── brain ──
c brain-ls -- brain ls
c brain-ls-folder -- brain ls clients --org --limit 5
c brain-ls-empty -- brain ls empty
c brain-ls-tag -- brain ls --tag vip
c brain-ls-json -- brain ls --json
c brain-ls-badlimit -- brain ls --limit x
c brain-search -- brain search new clients
c brain-search-none -- brain search zzz
c brain-search-json -- brain search new --json
c brain-read -- brain read processes/onboarding
c brain-read-raw -- brain read /processes/onboarding/ --raw
c brain-read-private -- brain read "Mi nota" --private
c brain-read-404 -- brain read missing
c brain-write-file -- brain write sales/pricing --file "$fx/brain-note.md" --title Pricing --tags "a, b"
c brain-write-stdin "line one" -- brain write sales/pricing --private
c brain-write-append "one more line" -- brain write people/ana --append
c brain-write-nofile -- brain write sales/pricing --file /nonexistent/x.md
c brain-rm-y -- brain rm sales/pricing -y
c brain-rm-private -- brain rm ideas --private -y
c brain-rm-org -- brain rm clients/acme --org -y
c brain-write-org -- brain write clients/acme --org --file "$fx/brain-note.md"
c brain-rm-confirm "y" -- brain rm sales/pricing
c brain-rm-cancel "n" -- brain rm sales/pricing
c brain-rm-404 -- brain rm missing -y
c brain-graph -- brain graph
c brain-graph-empty -- brain graph --private
c brain-graph-truncated -- brain graph --org
c brain-help -- brain help
c brain-nosub -- brain
c brain-unknown -- brain frobnicate
c brain-badscope -- brain ls --scope x
HIVEFLOW_LANG=es c brain-es -- brain graph
HIVEFLOW_LANG=es c brain-es-read -- brain read processes/onboarding
CASE_CFG="$N" c brain-noauth -- brain ls
c brain-skill-read -- brain read skills/pitch-deck
HIVEFLOW_LANG=es c brain-skill-read-es -- brain read skills/pitch-deck
c brain-skill-write "x" -- brain write skills/pitch-deck
c brain-skill-write-folder "x" -- brain write skills/new-one
HIVEFLOW_LANG=es c brain-skill-write-es "x" -- brain write skills/pitch-deck
c brain-skill-rm -- brain rm skills/pitch-deck -y
HIVEFLOW_APP_URL=http://localhost:3000/ c brain-skill-rm-appurl -- brain rm skills/pitch-deck -y
HIVEFLOW_LANG=es c brain-skill-ls-es -- brain ls
HIVEFLOW_LANG=es c brain-skill-search-es -- brain search new

# ── blurb / swarm ──
c blurb-usage -- blurb
c blurb-list -- blurb list
c blurb-emotion-usage -- blurb emotion
c blurb-status-nobridge -- blurb status
c swarm-status -- swarm status

echo ""
echo "account parity: $pass passed, $fail failed"
[ "$fail" -eq 0 ] || { printf '  failed: %s\n' "${failed[@]}"; exit 1; }
