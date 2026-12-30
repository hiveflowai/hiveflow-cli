# 🐝 Hiveflow CLI

[![npm version](https://img.shields.io/npm/v/@hiveflow/cli.svg)](https://www.npmjs.com/package/@hiveflow/cli)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![GitHub issues](https://img.shields.io/github/issues/hiveflowai/hiveflow-cli.svg)](https://github.com/hiveflowai/hiveflow-cli/issues)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](rust/)
[![rust-ci](https://github.com/hiveflowai/hiveflow-cli/actions/workflows/rust-ci.yml/badge.svg)](https://github.com/hiveflowai/hiveflow-cli/actions/workflows/rust-ci.yml)

> **Hiveflow CLI 2.0 is written in Rust.** One self-contained binary for macOS, Linux and Windows (x86_64 and ARM64): no bash, jq or curl required, starts in ~4 ms instead of ~45 ms, and updates itself. Same commands, same output, same `~/.config/hiveflow` config as the 1.x bash CLI — verified case by case with a bash ↔ Rust parity suite (306 cases) on macOS, Raspberry Pi and Jetson. The bash CLI stays in the repo as a fallback.

A single entry point for **your entire AI coding stack**. Three powerful layers:

1. **CLI router** — orchestrates Claude Code, Gemini, Codex and Aider: infers the task type and launches the best installed CLI.
2. **Native agent** — its own agentic engine with a full tool-use loop (reads, edits, executes, searches, delegates to subagents) against the claude/chatgpt/gemini API. No dependency on any external CLI. With permissions, sessions, hooks, skills and MCP.
3. **Workers & automation** — local agents watching kanban boards: support tickets→PR pipeline, custom playbooks for sales/ops, parallel execution with human-in-the-loop gates. With metrics, evals and a CI gate.

```
$ hiveflow
  🐝 Welcome to Hiveflow 👋

hiveflow (auto·auto) ❯ fix the login bug
  › Router: task 'quick-fix' → codex

hiveflow (auto·auto) ❯ /agent refactor src/auth.js and run the tests
hiveflow (auto·safe) ❯ /worker list
hiveflow (auto·auto) ❯ /help
```

## Why Open Source?

**Transparency = Trust.** When you run `curl | bash` to install a development tool that touches your codebase, you deserve to audit every line. This CLI is MIT-licensed and fully auditable — inspect the code, report issues, contribute improvements.

The CLI is your on-ramp to the [Hiveflow platform](https://hiveflow.ai): visual workflow orchestration, remote control across devices, team collaboration, and workers that turn kanban boards into autonomous agents. Open-sourcing the CLI brings developers into the ecosystem while keeping our competitive advantage where it belongs: the platform itself.

## Documentation

| | |
|---|---|
| **[GUIDE.md](GUIDE.md)** | 📖 **Start here** — the map of the layers, first steps, daily usage, common problems |
| This README | Quick reference for every command |
| [SECURITY.md](SECURITY.md) | Security policy and vulnerability reporting |
| `/help` · `/help <command>` | Help inside the CLI itself |

## Installation

macOS and Linux (no npm, git or Rust toolchain required):

```bash
curl -fsSL https://hiveflow.ai/install.sh | bash
hiveflow      # or the shortcuts: hive · hf · flow
```

It downloads the binary for your platform from [GitHub Releases](https://github.com/hiveflowai/hiveflow-cli/releases), checks its SHA-256 and installs it in `~/.local/bin`. If there is no binary for your platform it falls back to the bash CLI.

Windows (PowerShell):

```powershell
irm https://hiveflow.ai/install.ps1 | iex
```

Installs `hiveflow.exe` in `%LOCALAPPDATA%\hiveflow\bin` and adds it to your user PATH. Git Bash is optional: it is only used to run shell commands from the agent (otherwise PowerShell) and by the swarm engine.

Update at any time with `hiveflow update` (the binary also checks for new releases on its own; opt out with `HIVEFLOW_NO_AUTO_UPDATE=1`).

With npm (bash CLI 1.x for now):

```bash
npm install -g @hiveflow/cli
```

Or from source:

```bash
git clone https://github.com/hiveflowai/hiveflow-cli.git
cd hiveflow-cli/rust && cargo build --release   # → rust/target/release/hiveflow
# bash CLI (development): cd hiveflow-cli && ./install.sh
```

First run: welcome + Hiveflow account connection. **Subscription** login works like Claude Code's: it shows a code, opens the browser at `app.hiveflow.ai/cli-login`, you authorize and the CLI receives its credential on its own (no browser: it gives you the URL and the code so you can do it from any device). You can also paste an **API key** `hf_...` from your profile.

For the agent's LLM you have two paths (`/llm`): **your Hiveflow account** (tokens run against your plan's credits, no provider API key needed) or **your own API key** for claude/chatgpt/gemini.

## `/` Commands

### 🔧 AI CLIs (router layer)
| | |
|---|---|
| `/tools` | See the CLIs and their status |
| `/install <tool\|all>` | Install claude, gemini, codex, aider |
| `/use <tool\|native\|auto>` | Active CLI, `native` (own agent), or `auto` (routing per task) |
| `/mode <safe\|auto>` | `safe` (default): they ask first, and without a terminal only a closed list runs · `auto`: no prompts at all, only if you choose it |
| `/route <text>` | Preview the router's decision |
| `/health` | Verify they respond |

### 🤖 Native agent (own agentic engine, no external CLIs)

Full tool-use loop against the API of the provider you choose (claude/chatgpt/gemini):
**read_file · write_file · edit_file · bash_exec · web_fetch · grep_search · glob_files · subagent** (+ tools from connected MCP servers).

| | |
|---|---|
| `/agent <prompt>` | One-shot: the agent reads, edits, executes and responds |
| `/agent` | Interactive multi-turn (auto-persisted, resumable sessions) |
| `/plan <task>` | Plan mode: explores and proposes **without executing** (read-only tools) |
| `/cost` | Input/output tokens consumed in the session |
| `/use native` | Send all free-form REPL text to the native agent |
| `/permissions` | Persistent tool allowlist (`list · allow · deny · remove`) + hard denylist against `rm -rf /` |
| `/sessions` | Sessions: `list · show · resume <id> · remove · migrate` |
| `/skills` | Custom slash commands in markdown (`list · show · install · remove`) — ships builtins: `/analyze /refactor /security /test /docs ...` |
| `/hooks` | Pre/post hooks for every tool (`list · add · remove`) |
| `/mcp` | MCP servers: `list · add · remove · test` (`enabled` ones auto-connect when the agent starts) |

In `/mode safe` (the default) every mutating tool asks for confirmation; an external CLI that cannot ask (`claude -p`) gets only read, search and edit inside the current folder. `/mode auto` acts with no prompts: it is your explicit choice and the CLI warns when you switch. The router treats `native` as a full-fledged candidate: with no CLIs installed, with just your API key, everything works.

**Project context**: on startup, the agent injects your `AGENTS.md`/`CLAUDE.md` from the current directory + the repo structure as system prompt (opt out with `HIVEFLOW_NO_PROJECT_CONTEXT=1`).

### 🎫 Support tickets → PR
| | |
|---|---|
| `/switch` · `hiveflow switch [status]` | 🔒 Security master switch: state of each layer (all of Hiveflow, personal, organization), the organizations you administer and your devices, and what is blocking this CLI |
| `hiveflow switch off [personal \| org [<id>] \| orgs \| device <kind> <id> \| this \| agent <id>] [--reason "…"] [--yes]` | Turn a layer off (asks first unless `--yes`). Turning it back on is only for a signed-in person in the Hiveflow app; a blocked command exits with code 4 |
| `/tickets setup` | Connect to the Hiveflow backend (API, org, kanban board, support chat) |
| `/tickets` | List the board's tickets |
| `/fix <ticket-id> [--dry-run]` | Full pipeline: **1)** reads the ticket and the user's chat → **2)** AI triage (fix / missing info / duplicate / not-a-bug) and which catalog repos it touches → **3)** isolated worktree with branch `fix/<ticketId>` from the repo's base → **4)** implements with agents → **5)** tests → **6)** security review + e2e → **7)** diff guard + PR → notifies the ticket's chat and moves it to **"Espera Aprobación"** (Awaiting Approval) |
| `/tickets watch` | One pass of the autonomous agent (priority queue, cap per pass, flood detection) |
| `/tickets sync` | Rebases the bot's open PRs onto their base; real conflicts → human alert |
| `/tickets cron on\|off\|status` | Autonomous agent every 5 min |
| `/tickets stats [days]` | 📊 Harness telemetry: PR acceptance rate, average time to PR, where it fails and why tickets get filtered |
| `/intake` | 📥 Other sources: prod alerts, tech debt (FIXME/HACK), npm audit |
| `/eval` | 🧪 Test bench from your real commits: does a change improve or worsen things? |
| `/review` | 👀 The agent reviews PRs opened by humans |
| `/deploy check` | 🚀 Did what got merged break production? |
| `/routing` | 🧭 Which CLI works best in each repo (learned from history) |
| `/loop trace <id>` | 🔁 Audit the loop: what it tried and what it verified |
| `/remote` | 🖥️ Run tickets on nodes (this PC or another machine) |

**CI gate:** after opening the PR, the pipeline waits for the repo's checks (`gh pr checks`). CI green → the ticket moves to "Espera Aprobación" (Awaiting Approval); CI red or pending → the PR stays open, the chat is notified and the ticket goes back to the queue. Disable with `.tickets.ci_gate = false`.

**Production protections:** ticket content treated as untrusted (anti prompt-injection) · PRs blocked if they touch `.env`/secrets/CI, if the diff is oversized or empty · `.env`+`node_modules` injected into the worktree with no commit risk · timeouts on agents and tests · 1 ticket = 1 PR (idempotent retries) · ticket flood = pause + alert (systemic incident) · GC of zombie worktrees.

### 🐝 Workers (your boards, your playbook)
| | |
|---|---|
| `/worker add` | Wizard: board, columns, playbook, **engine** (`native` or `claude`, only offered if Claude Code is installed), **working folder** (`cwd`), cadence |
| `/worker list\|show\|rm <name>` | Manage workers (`show` prints engine, folder and attachment settings) |
| `/worker set <name> <field> <value>` | Edit `engine` (`native\|claude`), `cwd` (absolute path), `download_attachments` (`true\|false`) or `timeout` (seconds) without recreating the worker |
| `/worker run <name>` · `/worker cron on <name>` | One pass now · a pass every N min (the cron line `cd`s into the worker's `cwd`) |
| `/worker allow <name>` | Review and approve, once, what the worker may do without asking (see below) |
| `/worker auto <name> on\|off` | No prompts for that worker. Needs a terminal and typing its name; `off` goes back to the list |

**Engine `claude` and large attachments.** With `engine=claude` each card runs `claude -p "<prompt>" --allowedTools <its approved list> --output-format text` inside `cwd` (so the folder's `CLAUDE.md`, skills and repos apply), under the same timeout watchdog, using the machine's own Claude Code login — Hiveflow stores no token. Before the agent runs, the card's attachments (`card.files`) are downloaded to `<cwd>/.hiveflow/cards/<cardId>/raw/` (expired URLs are re-signed via `/api/files/refresh-url`; files already there with the same size are skipped). The agent writes results to `.../out/` and announces each file to send back with a line `HF_ATTACH: /absolute/path`; the worker uploads it with multipart (`/api/files/multipart/init` → PUT parts → `complete`), appends it to the card's files and comments `adjunté <name> (<MB>)`. Only files inside `out/` are uploaded. Workers without these fields behave exactly as before.

**Permissions without a terminal.** Nobody can answer a prompt in a cron pass, so prompts are never switched off by default. Each worker runs with a **closed list** you approve once on that machine (`/worker allow <name>`, also offered at the end of `/worker add`): read, search and edit files inside its `cwd`, plus the exact commands you add (`npm test`, `git status`, `Bash(git log:*)`). Anything else is denied. Rules that would open everything are refused: plain `Bash`, wildcards on interpreters, package runners, `make`, network tools or `git` without a subcommand, and chained commands (`;`, `&&`, `|`). Until the list is approved the worker keeps its heartbeat but takes no cards. Permissions never come from the web: `/worker import` keeps the ones approved locally. `/worker auto <name> on` removes prompts for that worker; it needs a terminal and typing the worker's name, and it's your call.

```bash
hiveflow worker set editor-reels engine claude
hiveflow worker set editor-reels cwd "/Users/me/brand"
hiveflow worker set editor-reels timeout 3600   # video editing takes a while
```

### 🤖 Your agent team (the Agents tab, from the terminal)
| | |
|---|---|
| `/agents` | List your agents: state and whether their computer is connected |
| `/agents <name\|id>` | Open an agent's conversation: history with attachments as numbered URLs, talk to it, `/open N` opens attachment N, `/refresh`, `/back` |
| `/remote control --agent <name>` | Connect **this terminal** as that agent's computer: it can delegate tasks here (files, code, images, web pages) and send files back |

#### Soul and Memory
Your agents have a **Soul** (who they are) and a **Memory** (what they know about you), each a list of notes. By default all your agents share one Soul and one Memory (per organization); an agent can switch to its own.

| | |
|---|---|
| `/memory` · `/memory list [--soul] [--agent <name\|id>]` | Notes with their short id, who wrote them (you or which agent), dates, and usage (notes and chars vs. the limit). `--json` prints the raw data |
| `/memory add "<text>" [--soul] [--agent <a>]` | Add a note |
| `/memory edit <id> "<text>" [--soul] [--agent <a>]` | Rewrite a note — `<id>` is the full id or the 6-char short id |
| `/memory rm <id> [--soul] [--agent <a>] [-y]` | Delete a note (shows it and asks first unless `-y`) |
| `/memory mode <agent> [--soul own\|shared] [--memory own\|shared]` | Show or switch whether an agent uses its own Soul/Memory or the shared ones |

`/soul …` is `/memory … --soul`. Without `--agent` you edit the shared ones; `--agent` edits the agent's own and only works when its mode is `own`. From your shell: `hiveflow memory …`, `hiveflow soul …`. Uses your active organization; `HIVEFLOW_ORG_ID=<id>` picks another.

#### Brain
Your organization's **Brain**: Markdown notes with `[[wikilinks]]`, backlinks, search and a graph, the same notes you see under Brain in the app (and that Genius and your agents read and write). Notes are shared with the organization unless you make them private. A `/` in a slug is a folder (`clients/acme`). From your shell:

| | |
|---|---|
| `hiveflow brain ls [folder] [--tag t] [--private\|--org] [--limit N]` | List notes (all, one folder or one tag), with title, date, tags and which ones are private. `--cursor` gets the next page |
| `hiveflow brain search <text> [--limit N]` | Full-text search with snippets |
| `hiveflow brain read <slug> [--private] [--raw]` | A note with its links and backlinks. `--raw` prints only the Markdown body (pipe-friendly) |
| `hiveflow brain write <slug> [--file f \| stdin] [--title t] [--tags a,b] [--private\|--org] [--append]` | Create or replace a note (up to 200 KB); `--append` adds the text to the end of the note. Without `--private`/`--org` it updates the note that slug already names (your private one first), or creates an organization note |
| `hiveflow brain rm <slug> [--private\|--org] [-y]` | Delete a note (asks first unless `-y`) |
| `hiveflow brain graph [--private\|--org]` | Graph summary: notes, links, folders, the most connected notes and the orphans |

`--json` prints the raw data of `ls`, `search`, `read` and `graph`. Uses your active organization; `HIVEFLOW_ORG_ID=<id>` picks another. `hiveflow brain help` lists everything.

#### Feed, Ideas and Goals
The tabs next to an agent's chat in the apps (only for the agent's owner). `<agent>` is its name, full id or the 6-char id `/agents` shows; inside a conversation (`/agents <name>`) leave it out and they work on that agent.

| | |
|---|---|
| `/feed <agent> [--limit N]` | What the agent posted for you (summaries, reports, alerts), pinned first; marks them read. `--pin <id>`, `--unpin <id>`, `--rm <id> [-y]` |
| `/ideas <agent> [--all\|--accepted\|--dismissed]` | What it proposes to do (new ones by default) |
| `/ideas <agent> accept <id> [note…]` | Go ahead: the agent starts on it in its chat (`hiveflow agents <name>` to follow it) |
| `/ideas <agent> dismiss <id>` · `/ideas <agent> think` | Dismiss an idea · ask for new ideas now |
| `/goals <agent> [--done\|--all]` | Goals it keeps track of for you |
| `/goals <agent> add "<title>" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]` | New goal; `--plan` has the agent plan it in its chat. Categories: work, money, health, learning, relationships, home, other |
| `/goals <agent> done\|drop\|rm <id>` · `/goals <agent> edit <id> [--title …] [--note …]` | Mark done · stop tracking · delete · edit |
| `/proactive <agent> [on\|off] [--hour H]` | The daily review (ideas every morning), in your machine's time zone; without arguments shows it with the unread/new/tracking counts |

Ids: the 6 characters the lists show. From your shell: `hiveflow feed|ideas|goals|proactive …`.

#### Mail
Each agent can have its own address (`<handle>@in.hiveflow.ai`): it receives and sends email, and takes orders by email from your trusted senders. Owner only.

| | |
|---|---|
| `/mail <agent> [--sent] [--unread] [--limit N]` | Inbox (or sent) with the address, storage used (of 2 GB) and sends today vs. the daily limit |
| `/mail <agent> read <id>` | Headers, text and attachment links (signed, 15 min). HTML is never rendered: an HTML-only email shows its text |
| `/mail <agent> send --to a@b [--to …] [--cc …] --subject "…" [--body "…"]` | Send; without `--body` the text comes from stdin |
| `/mail <agent> reply <id> [--all] "…"` · `unread <id>` · `rm <id> [-y]` | Reply (to everyone) · mark unread · delete |
| `/mail <agent> setup [handle] [--yes]` | Create the address (the suggested handle if you leave it out). It is permanent: it can't be changed later, so it asks first (`--yes` without a terminal) |
| `/mail <agent> on\|off` · `wake trusted\|all` | Turn it on/off · who can give it orders by email |
| `/mail <agent> trust [add\|rm\|verify] <email>` | Trusted senders; `add` emails a 6-digit code and asks for it (`--code` to pass it) |

Also from your shell: `hiveflow agents`, `hiveflow agents <name>`. Attachment names and URLs are clickable links (OSC 8) in iTerm2, VS Code, WezTerm, Ghostty and Kitty; in macOS Terminal.app the URL is printed on its own line (cmd + double-click opens it). `HF_LINKS=0` forces plain URLs. (The swarm's per-agent tool picker lives under `/swarm tool list|choose|set`.)

### 💬 Direct API chat (no CLIs, no tools)
| | |
|---|---|
| `/llm` | Pick a provider: **hiveflow** (your plan's credits, no API key) or claude/chatgpt/gemini with your key — also configures the native agent |
| `/ask <question>` | One-off query to the configured provider |

### 👤 Account & environment
`/status` · `/login` · `/logout` · `/help` · `/exit`

`/env` shows where the CLI points; `/env prod|local|dev|<url|host:port>|reset` switches it (saved in the config; the status line shows `prod · api.hiveflow.ai`, `local · localhost:3001`, `custom · 10.0.0.75:3001`). Each environment keeps its own session: the first time you switch, run `/login` there. `HIVEFLOW_API_URL=…` still wins for a single run, and `HIVEFLOW_CONFIG_DIR=…` gives you a fully separate config.

**Anything that doesn't start with `/` is a code request** — the router infers the task type (es/en) and launches the best installed CLI (or the native agent, if that's what's available or what you pinned).

## Architecture

The Rust binary (`rust/`) is a faithful port of the bash CLI: every module of `lib/` has its counterpart in `rust/src/`, and the bundled resources (skills, helpers) are embedded in the binary. Port strategy, endpoint map and per-module checklist: [`docs/rust-port/`](docs/rust-port/README.md); releases and installers: [`docs/rust-port/DISTRIBUTION.md`](docs/rust-port/DISTRIBUTION.md).

```
hiveflow-cli/
├── rust/                # Hiveflow CLI 2.x — the Rust binary
│   ├── src/core/        #   config, auth, api, REPL, router, remote control, update…
│   ├── src/agent/       #   native agentic engine + tools
│   └── tests/           #   unit/integration tests + bash ↔ Rust parity suite
├── installer/           # install.sh (macOS/Linux) · install.ps1 (Windows)
├── hiveflow.sh          # entry: welcome, auth, REPL, subcommands
├── lib/core/            # UI, config, auth, tools, router, llm, agent, repl,
│                        # tickets, intake, eval, deploy, review, loop, remote
├── lib/agent/           # native agentic engine (vendored from asis-coder):
│   ├── tool_calling.sh  #   multi-provider ReAct loop (anthropic/openai/gemini)
│   ├── tools/           #   read/write/edit/bash/web_fetch/grep/glob/subagent
│   ├── permissions.sh   #   allowlist + hard denylist + confirmation
│   ├── sessions.sh      #   persistent multi-turn sessions
│   ├── hooks.sh         #   pre/post tool hooks
│   ├── skills.sh        #   custom slash commands (markdown)
│   └── mcp_client.sh    #   MCP client (stdio JSON-RPC)
└── lib/skills/builtin/  # bundled skills (/analyze /refactor /security ...)
```

The agent engine keeps its state under `~/.config/coder-cli` (permissions, sessions, hooks, mcp.json). Hiveflow's own config lives in `~/.config/hiveflow/config.json`.

## Non-interactive / embedded usage

```bash
# Router → external CLIs
hiveflow -p "write tests for src/auth.js"

# Native agent one-shot: stdout = model response, real exit code.
# Embeddable in scripts, CI or other apps with no prior config:
export HIVEFLOW_LLM_PROVIDER=claude HIVEFLOW_LLM_KEY=sk-... HIVEFLOW_LLM_MODEL=claude-sonnet-4-6
hiveflow agent "fix the TODO in src/auth.js and run the tests"

# Multi-turn with a resumable session
hiveflow agent                      # interactive
hiveflow agent --session <id>      # resume

# Plan mode (read-only) and structured output for pipelines
hiveflow agent --plan "migrate auth to JWT"
hiveflow agent --json "run npm test and summarize"   # → {ok, exit, response, tokens_in, tokens_out}

# Passthrough for systemd/cron/scripts
hiveflow tickets watch
```

Without a terminal, mutating tools run only if they are in your `/permissions` allowlist; the rest are denied. `--yes` switches prompts off for that one run (like `/mode auto`): use it only when you decide to.

## Telemetry

The CLI sends anonymous usage stats to help us see which commands are used and which fail. A one-time notice is printed (stderr) the first time.

**What is sent** (events `cli_installed` once and `cli_command_run` per command): the subcommand **name** only (`agent`, `deploy`, `repl`…; anything else is `unknown`), exit code, duration in ms, OS, architecture and CLI version. If the API returned your Hiveflow user id at login it is used as the id; otherwise a random anonymous id stored in `~/.config/hiveflow/config.json` (`.telemetry.anonymous_id`).

**Never sent:** arguments, prompts, file names or contents, paths, environment variables, tokens or API keys.

It never slows a command down: the stats go out in the background after the command ends, with a 2-second limit. Development builds (`cargo build`, a git checkout of the bash CLI) send nothing.

**Turn it off** (any of these):

```bash
hiveflow telemetry off        # saved in the config (.telemetry.enabled = false); `on` / `status`
export HIVEFLOW_TELEMETRY=0
export DO_NOT_TRACK=1
```

See exactly what would be sent, without sending it: `HIVEFLOW_TELEMETRY_DEBUG=1 hiveflow --version`.

Crash reports (Rust panics) go to Sentry only if the binary was built with, or run with, `HIVEFLOW_SENTRY_DSN`; without it nothing is reported. Secrets are scrubbed from the panic message.

## Rust port (experimental, not distributed yet)

The repo also contains a port of this CLI to a single Rust binary, `hiveflow`, in [`rust/`](rust/). It aims at the same commands, flags, output, `~/.config/hiveflow/config.json` and backend requests as the bash CLI.

- **Which one do you run?** The bash CLI (`hiveflow.sh` + `lib/`) is still the one that `install.sh` and the npm package `@hiveflow/cli` install. Nothing in those changed; the Rust binary is not installed by them.
- **Not distributed yet:** there are no prebuilt binaries, no `install.sh` path, no per-platform npm packages, no auto-update and no Windows build. To try it you have to build it from source (needs a Rust toolchain):

```bash
cd rust
cargo build --release
./target/release/hiveflow --version
cargo test        # unit + parity integration tests
```

- **Parity status**, as recorded in [`docs/rust-port/CHECKLIST.md`](docs/rust-port/CHECKLIST.md) (as of 2026-12-03): no row is left pending; the endpoint map in [`docs/rust-port/ENDPOINTS.md`](docs/rust-port/ENDPOINTS.md) has 123 rows: 107 `[x]` verified, 2 `[~]` ported without an automatic test, 14 `[-]` intentional differences.
- Strategy and per-module details: [`docs/rust-port/README.md`](docs/rust-port/README.md) (in Spanish).

## Tests

```bash
cd rust && cargo test                              # Rust: unit + integration (Linux, macOS, Windows in CI)
HF_RUST_BIN=$PWD/target/debug/hiveflow \
  bash tests/parity/cases/core.sh                  # bash ↔ Rust parity (also engine, account, devops, shell, tools)
npm test                                           # bash CLI: 52 suites, offline with mocks
```

## Requirements

**Rust binary (2.x):** nothing — macOS 11+, Linux (static musl build, any distro, x86_64/ARM64) or Windows 10+. Optional: Git Bash on Windows, bash 4+ for the swarm engine.
**Bash CLI (1.x):** `bash`, `jq` ≥ 1.7, `curl`.
The AI CLIs install from the REPL (`/install all`) · The native agent only needs an API key (`/llm`).
