//! Port de lib/core/repl.sh — el REPL interactivo de Hiveflow:
//!   /comando → acción de hiveflow (lista completa en /help)
//!   texto    → petición de código, ruteada al tool activo (o auto)
//!
//! Con TTY lee con rustyline (historial, "/" con el buffer vacío abre la paleta,
//! shift+tab alterna auto ⇄ safe, statusline debajo del prompt). Sin TTY lee
//! líneas tal cual de stdin y sale en EOF, igual que bash.
use crate::agent::{hooks, mcp_client, permissions, sessions, skills};
use crate::core::{
    agent, agents, auth, config, deploy, engine, eval, i18n::{self, is_es, t}, intake, llm, loops, mail, memory, metrics,
    remote, review, router, tabs, tickets, tools, ui, update, workers,
};
use serde_json::Value;
use std::io::{IsTerminal, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

const B: &str = ui::BOLD;
const R: &str = ui::RESET;
const D: &str = ui::DIM;

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn env_set(k: &str) -> bool { !env(k).is_empty() }

/// Palabras como las deja `$args` sin comillas en bash (separación por espacios).
pub fn words(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }

/// hf_active_tool
pub fn active_tool() -> String { config::active_tool() }
/// hf_active_mode
pub fn active_mode() -> String { config::active_mode() }

/// hf_prompt_label
pub fn prompt_label() -> String {
    let mut tool = active_tool();
    if tool.is_empty() { tool = "auto".into(); }
    format!("{}hiveflow{R} {D}({tool}·{}){R} ❯ ", ui::HONEY, active_mode())
}

/// HF_ENGINE_LOADED: los módulos del swarm cargan (bash 4+ y fuentes presentes).
fn engine_loaded() -> bool { engine::loaded() }

// ── /help ─────────────────────────────────────────────────────

/// hf_help_topic: detalle de un comando (/help fix, /help tickets…).
pub fn help_topic(topic: &str) {
    let tp = topic.strip_prefix('/').unwrap_or(topic);
    println!();
    if is_es() { help_topic_es(tp) } else { help_topic_en(tp) }
    println!();
}

fn p(s: &str) { println!("{s}"); }

fn swarm_not_loaded() {
    ui::err(&t("Swarm/Ralph modules are not loaded yet — run /swarm to download them with your Hiveflow account", "Los módulos Swarm/Ralph aún no están cargados — ejecuta /swarm para descargarlos con tu cuenta Hiveflow"));
}

fn tools_banner() -> String {
    let v = env("CODER_AGENTIC_TOOLS_BANNER");
    if v.is_empty() { crate::agent::tool_calling::TOOLS_BANNER.to_string() } else { v }
}

/// hf_help_topic_en
pub fn help_topic_en(tp: &str) {
    match tp {
        "tools" | "install" | "use" | "mode" | "route" | "health" => {
            p(&format!("  {B}AI CLIs{R}"));
            p("    /tools              Table of CLIs: installed or not, version, what each is for");
            p("    /install <tool|all> Install claude, gemini, codex or aider");
            p("    /use <tool|auto>    Set the active CLI. 'auto' = the router picks by task type");
            p("    /mode <auto|safe>   auto: CLIs act on their own · safe: they ask for confirmation");
            p("    /route <text>       Preview which CLI would be picked, without running anything");
            p("    /health             Check that the CLIs respond");
            p("");
            ui::dim("The prompt always shows the state: hiveflow (tool·mode) ❯");
        }
        "fix" => {
            p(&format!("  {B}/fix <ticket-id> [--dry-run]{R}"));
            p("  Resolves a ticket end to end. Seven steps:");
            p("    1. Reads the ticket and the user conversation");
            p("    2. Triage: is it a bug? missing info? duplicate? too big?");
            p("       and decides which repos it touches");
            p("    3. Isolated worktree with branch fix/<ticket> (your checkout is untouched)");
            p("    4. Implements with an agent, including a reproduction test");
            p("    5. Repo tests");
            p("    6. Security review + e2e");
            p("    7. Diff guard → PR → waits for CI → notifies → moves the ticket");
            p("");
            ui::dim("--dry-run shows what it would do without touching anything. Use it the first time.");
        }
        "tickets" | "cron" | "watch" | "stats" | "sync" => {
            p(&format!("  {B}Support tickets{R}"));
            p("    /tickets            List the board's tickets");
            p("    /tickets setup      Configure backend, org, kanban board and chat");
            p("    /tickets watch      One agent pass (what the cron runs)");
            p("    /tickets cron on    Autonomous agent every 5 min");
            p("    /tickets cron off   Turn it off · cron status: see the latest passes");
            p("    /tickets sync       Rebase open PRs so they stay mergeable");
            p("    /tickets stats [d]  Metrics: acceptance, rejections, where it fails");
            p("");
            ui::dim(&format!("Cron flow: takes the N highest-priority tickets from '{}',", tickets::col_trigger()));
            ui::dim("works each one in isolation, opens a PR and leaves it for your approval.");
        }
        "intake" | "alert" | "debt" | "audit" => {
            p(&format!("  {B}/intake — feed the queue from other sources{R}"));
            p("    /intake alert <f.json|->  Sentry/monitoring alert (level → priority)");
            p("    /intake debt [n]          Searches FIXME/HACK/XXX in your repos");
            p("    /intake audit [n]         npm audit: critical and high vulnerabilities");
            p("    /intake scan              debt + audit in one pass");
            p("");
            ui::dim("Everything enters as a normal ticket: the pipeline doesn't distinguish the origin.");
        }
        "eval" | "routing" => {
            p(&format!("  {B}Measure and tune the agent{R}"));
            p("    /eval add <repo> <sha>  Add one of your fix commits as a test case");
            p("    /eval run [n]           Run the bench and score 0-100");
            p("    /eval compare           Compare the last two runs");
            p("    /routing                Which CLI works best in each repo");
            p("");
            ui::dim("To know if a change helps: /eval run → change something → /eval run → /eval compare");
        }
        "loop" | "trace" => {
            p(&format!("  {B}Agentic loops{R}"));
            p("    /loop stats        Loops executed and how they ended");
            p("    /loop trace <id>   Full trajectory: each iteration and its verdict");
            p("");
            p("  The loop lives inside /fix: implement → THE ORCHESTRATOR runs the");
            p("  tests → if they fail, another iteration with the real error. Fresh");
            p(&format!("  context each round, at most {} iterations.", loops::loop_max_iter()));
            p("");
            ui::dim("Brakes: iterations · time · no-progress · test weakening.");
        }
        "review" => {
            p(&format!("  {B}/review [n|repo <name>]{R}"));
            p("  The agent reviews PRs opened by PEOPLE (not its own).");
            p("  Looks for bugs, security issues and untested logic. Ignores style.");
            p("");
            ui::dim("Always comments, never blocks: approval remains human.");
        }
        "deploy" => {
            p(&format!("  {B}/deploy{R}"));
            p("    /deploy setup   Configure the health endpoints to watch");
            p("    /deploy check   Check right now whether they're healthy");
            p("    /deploy watch   Check and, if something is down, see whether it");
            p("                    matches a recent merge from the bot");
        }
        "swarm" | "agents" | "ralph" | "prd" | "dashboard" => {
            if engine_loaded() {
                p(&format!("  {B}Swarm and autonomous development{R}"));
                p("    /swarm              Status (or /swarm help for full detail)");
                p("    /swarm wizard       Assistant to set up the device swarm");
                p("    /swarm tool         Which CLI each swarm agent uses: list · choose · set");
                p("    /dashboard          Live dashboard");
                p("    /prd                Generate a feature PRD");
                p("    /ralph              Autonomous loops over a PRD");
            } else { swarm_not_loaded(); }
        }
        "memory" | "soul" => memory::hf_memory_help(),
        "feed" => tabs::hf_feed_help(),
        "ideas" => tabs::hf_ideas_help(),
        "goals" => tabs::hf_goals_help(),
        "proactive" => { tabs::proactive_cmd(&["help".to_string()]); }
        "mail" => mail::hf_mail_help(),
        "llm" | "ask" => {
            p(&format!("  {B}Direct API chat{R} {D}(without going through the CLIs){R}"));
            p("    /llm             Choose provider (claude/chatgpt/gemini), key and model");
            p("    /ask <question>  One-off query");
        }
        "agent" | "native" | "permissions" | "sessions" | "skills" | "hooks" | "mcp" | "new" | "resume" | "conversation" => {
            p(&format!("  {B}Conversation{R} {D}(the main prompt IS one continuous thread){R}"));
            p("    /new [name]         Start a new conversation (fresh id, optional name)");
            p("    /resume [id]        Pick a past conversation, see its transcript, keep going");
            p("");
            p("  Free text routed to the native agent continues the active thread");
            p("  (memory across turns, auto-compaction). Exchanges done via external");
            p("  CLIs (claude/gemini/…) are recorded in the same thread as '[via tool]'.");
            p("  The statusline shows the active thread: 🧵 <id>");
            p("");
            p(&format!("  {B}Native agent{R} {D}(own agentic engine: tool-use loop + permissions){R}"));
            p("    /agent <prompt>     One-shot: the agent reads, edits, runs and answers");
            p("    /agent              Interactive multi-turn (auto-persisted sessions)");
            p("    /plan <task>        Plan mode: explores and proposes without executing (read-only)");
            p("    /cost               Input/output tokens accumulated this session");
            p("    /use native         All free text in the REPL goes to the native agent");
            p("");
            p(&format!("  Tools: {} (+ MCP)", tools_banner()));
            p("  Providers: claude · chatgpt · gemini — configure with /llm");
            p("");
            p("    /permissions list|allow|deny|remove   Persistent tool allowlist");
            p("    /sessions list|show|resume|rm         Multi-turn sessions");
            p("    /skills list|show                     Custom slash commands (skills/)");
            p("    /hooks list|add|rm                    Pre/post hooks for each tool");
            p("    /mcp list|add|connect|tools           Connect MCP servers");
            p("");
            ui::dim("/mode safe: every mutating tool asks for confirmation. /mode auto: acts on its own.");
            ui::dim("Embeddable: hiveflow agent \"prompt\" · env HIVEFLOW_LLM_PROVIDER/KEY/MODEL · --yes");
        }
        "lang" | "language" | "idioma" => {
            p(&format!("  {B}/lang <en|es>{R}"));
            p("  Change the CLI language (persisted in your config).");
            p("  Also available via env: HIVEFLOW_LANG=es hiveflow");
        }
        "worker" | "workers" => {
            p(&format!("  {B}Workers{R} {D}(local agents watching YOUR boards — /tickets generalized){R}"));
            p("    /worker add            Wizard: board, columns, playbook, cadence");
            p("    /worker list|show|rm   Manage your workers");
            p("    /worker set <n> <field> <value>  engine (native|claude) · cwd · download_attachments · timeout");
            p("    /worker run <name>     One pass right now");
            p("    /worker cron on <name> Automatic pass every N min (per worker)");
            p("");
            p("  A worker watches ONE kanban column (e.g. 'To Do'), works each card");
            p("  with the native agent (or Claude Code with engine=claude) following");
            p("  YOUR playbook, and leaves results in 'QA' / 'Human in the loop'.");
            p("  Card attachments are downloaded to <cwd>/.hiveflow/cards/<id>/raw;");
            p("  files announced with 'HF_ATTACH: <path>' go back to the card.");
            p("  Production is moved by a person.");
            p("  /tickets remains the built-in DevOps worker (code → tests → PR).");
        }
        "remote" | "rc" | "control" => {
            p(&format!("  {B}Remote Control{R} {D}(drive this terminal from app.hiveflow.ai → Genius → Remote){R}"));
            p("    /remote control        Connect (resumes this terminal's cloud thread)");
            p("    /remote control new    Connect with a brand-new cloud conversation");
            p("    /remote control <id>   Connect resuming a specific conversation");
            p("    /remote stop           Disconnect");
            p("    /remote                Ticket-runner nodes (status · setup · start)");
            p("");
            p("  While connected the terminal stays fully usable: what you type here");
            p("  and what the web sends both land in the SAME Genius conversation,");
            p("  and the web sees the agent's steps streamed live.");
        }
        _ => ui::err(&format!("No help for '{tp}'. Topics: tools · agent · new · resume · remote · worker · fix · tickets · intake · eval · review · deploy · llm · lang")),
    }
}

/// hf_help_topic_es
pub fn help_topic_es(tp: &str) {
    match tp {
        "tools" | "install" | "use" | "mode" | "route" | "health" => {
            p(&format!("  {B}CLIs de IA{R}"));
            p("    /tools              Tabla de CLIs: instalado o no, versión, para qué sirve cada uno");
            p("    /install <tool|all> Instala claude, gemini, codex o aider");
            p("    /use <tool|auto>    Fija el CLI activo. 'auto' = el router elige por tipo de tarea");
            p("    /mode <auto|safe>   auto: los CLIs actúan solos · safe: piden confirmación");
            p("    /route <texto>      Previsualiza qué CLI elegiría, sin ejecutar nada");
            p("    /health             Comprueba que los CLIs responden");
            p("");
            ui::dim("El prompt muestra siempre el estado: hiveflow (tool·modo) ❯");
        }
        "fix" => {
            p(&format!("  {B}/fix <ticket-id> [--dry-run]{R}"));
            p("  Resuelve un ticket de principio a fin. Siete pasos:");
            p("    1. Lee el ticket y la conversación del usuario");
            p("    2. Triaje: ¿es un bug? ¿falta info? ¿duplicado? ¿demasiado grande?");
            p("       y decide qué repos toca");
            p("    3. Worktree aislado con rama fix/<ticket> (tu checkout no se toca)");
            p("    4. Implementa con un agente, incluyendo test de reproducción");
            p("    5. Tests del repo");
            p("    6. Revisión de seguridad + e2e");
            p("    7. Guard del diff → PR → espera el CI → notifica → mueve el ticket");
            p("");
            ui::dim("--dry-run enseña qué haría sin tocar nada. Úsalo la primera vez.");
        }
        "tickets" | "cron" | "watch" | "stats" | "sync" => {
            p(&format!("  {B}Tickets de soporte{R}"));
            p("    /tickets            Lista los tickets del tablero");
            p("    /tickets setup      Configura backend, org, tablero kanban y chat");
            p("    /tickets watch      Una pasada del agente (lo que ejecuta el cron)");
            p("    /tickets cron on    Agente autónomo cada 5 min");
            p("    /tickets cron off   Apagarlo · cron status: ver últimas pasadas");
            p("    /tickets sync       Rebasa los PRs abiertos para que sigan mergeables");
            p("    /tickets stats [d]  Métricas: aceptación, rechazos, dónde falla");
            p("");
            ui::dim(&format!("Flujo del cron: coge los N más prioritarios de '{}',", tickets::col_trigger()));
            ui::dim("trabaja cada uno aislado, abre PR y lo deja para tu aprobación.");
        }
        "intake" | "alert" | "debt" | "audit" => {
            p(&format!("  {B}/intake — alimentar la cola desde otras fuentes{R}"));
            p("    /intake alert <f.json|->  Alerta de Sentry/monitoring (nivel → prioridad)");
            p("    /intake debt [n]          Busca FIXME/HACK/XXX en tus repos");
            p("    /intake audit [n]         npm audit: vulnerabilidades críticas y altas");
            p("    /intake scan              debt + audit de una pasada");
            p("");
            ui::dim("Todo entra como ticket normal: el pipeline no distingue el origen.");
        }
        "eval" | "routing" => {
            p(&format!("  {B}Medir y ajustar el agente{R}"));
            p("    /eval add <repo> <sha>  Añade un commit de fix tuyo como caso de prueba");
            p("    /eval run [n]           Ejecuta el banco y puntúa 0-100");
            p("    /eval compare           Compara las dos últimas ejecuciones");
            p("    /routing                Qué CLI funciona mejor en cada repo");
            p("");
            ui::dim("Para saber si un cambio mejora: /eval run → cambias algo → /eval run → /eval compare");
        }
        "loop" | "trace" => {
            p(&format!("  {B}Loops agénticos{R}"));
            p("    /loop stats        Loops ejecutados y cómo acabaron");
            p("    /loop trace <id>   Trayectoria completa: cada iteración y su veredicto");
            p("");
            p("  El loop vive dentro de /fix: implementa → EL ORQUESTADOR corre los");
            p("  tests → si fallan, otra iteración con el error real. Contexto fresco");
            p(&format!("  cada vuelta, máximo {} iteraciones.", loops::loop_max_iter()));
            p("");
            ui::dim("Frenos: iteraciones · tiempo · no-progreso · debilitamiento de tests.");
            ui::dim("");
        }
        "review" => {
            p(&format!("  {B}/review [n|repo <nombre>]{R}"));
            p("  El agente revisa los PRs abiertos por PERSONAS (no los suyos).");
            p("  Busca bugs, problemas de seguridad y lógica sin tests. Ignora el estilo.");
            p("");
            ui::dim("Siempre comenta, nunca bloquea: la aprobación sigue siendo humana.");
        }
        "deploy" => {
            p(&format!("  {B}/deploy{R}"));
            p("    /deploy setup   Configura los endpoints de salud a vigilar");
            p("    /deploy check   Comprueba ahora si están sanos");
            p("    /deploy watch   Comprueba y, si algo está caído, mira si coincide");
            p("                    con algún merge reciente del bot");
        }
        "swarm" | "agents" | "ralph" | "prd" | "dashboard" => {
            if engine_loaded() {
                p(&format!("  {B}Swarm y desarrollo autónomo{R}"));
                p("    /swarm              Estado (o /swarm help para todo el detalle)");
                p("    /swarm wizard       Asistente para montar el swarm de devices");
                p("    /swarm tool         Qué CLI usa cada agente del swarm: list · choose · set");
                p("    /dashboard          Dashboard en vivo");
                p("    /prd                Generar un PRD de feature");
                p("    /ralph              Loops autónomos sobre un PRD");
            } else { swarm_not_loaded(); }
        }
        "memory" | "soul" => memory::hf_memory_help(),
        "feed" => tabs::hf_feed_help(),
        "ideas" => tabs::hf_ideas_help(),
        "goals" => tabs::hf_goals_help(),
        "proactive" => { tabs::proactive_cmd(&["help".to_string()]); }
        "mail" => mail::hf_mail_help(),
        "llm" | "ask" => {
            p(&format!("  {B}Chat directo por API{R} {D}(sin pasar por los CLIs){R}"));
            p("    /llm             Elige proveedor (claude/chatgpt/gemini), key y modelo");
            p("    /ask <pregunta>  Consulta puntual");
        }
        "agent" | "native" | "permissions" | "sessions" | "skills" | "hooks" | "mcp" | "new" | "resume" | "conversation" | "conversacion" => {
            p(&format!("  {B}Conversación{R} {D}(el prompt principal ES un hilo continuo){R}"));
            p("    /new [nombre]       Nueva conversación (id nuevo, nombre opcional)");
            p("    /resume [id]        Elegir una conversación pasada, ver su transcript y seguir");
            p("");
            p("  El texto libre ruteado al agente nativo continúa el hilo activo");
            p("  (memoria entre turnos, auto-compactación). Lo que se resuelve con");
            p("  CLIs externos (claude/gemini/…) queda en el mismo hilo como '[via tool]'.");
            p("  La statusline muestra el hilo activo: 🧵 <id>");
            p("");
            p(&format!("  {B}Agente nativo{R} {D}(motor agentic propio: tool-use loop + permisos){R}"));
            p("    /agent <prompt>     One-shot: el agente lee, edita, ejecuta y responde");
            p("    /agent              Interactivo multi-turn (sesiones auto-persistidas)");
            p("    /plan <tarea>       Plan mode: explora y propone sin ejecutar (solo lectura)");
            p("    /cost               Tokens de entrada/salida acumulados en la sesión");
            p("    /use native         El texto libre del REPL va siempre al agente nativo");
            p("");
            p(&format!("  Tools: {} (+ MCP)", tools_banner()));
            p("  Providers: claude · chatgpt · gemini — configura con /llm");
            p("");
            p("    /permissions list|allow|deny|remove   Allowlist persistente de tools");
            p("    /sessions list|show|resume|rm         Sesiones multi-turn");
            p("    /skills list|show                     Slash commands custom (skills/)");
            p("    /hooks list|add|rm                    Hooks pre/post de cada tool");
            p("    /mcp list|add|connect|tools           Conectar servers MCP");
            p("");
            ui::dim("Modo /mode safe: cada tool mutante pide confirmación. /mode auto: actúa solo.");
            ui::dim("Embebible: hiveflow agent \"prompt\" · env HIVEFLOW_LLM_PROVIDER/KEY/MODEL · --yes");
        }
        "lang" | "language" | "idioma" => {
            p(&format!("  {B}/lang <en|es>{R}"));
            p("  Cambia el idioma del CLI (se guarda en tu config).");
            p("  También por env: HIVEFLOW_LANG=es hiveflow");
        }
        "worker" | "workers" => {
            p(&format!("  {B}Workers{R} {D}(agentes locales vigilando TUS tableros — /tickets generalizado){R}"));
            p("    /worker add            Wizard: tablero, columnas, playbook, cadencia");
            p("    /worker list|show|rm   Gestionar tus workers");
            p("    /worker set <n> <campo> <valor>  engine (native|claude) · cwd · download_attachments · timeout");
            p("    /worker run <nombre>   Una pasada ahora mismo");
            p("    /worker cron on <nom>  Pasada automática cada N min (por worker)");
            p("");
            p("  Un worker vigila UNA columna de un kanban (p.ej. 'Por Hacer'),");
            p("  trabaja cada card con el agente nativo (o Claude Code con");
            p("  engine=claude) siguiendo TU playbook, y deja el resultado en");
            p("  'QA' / 'Human in the loop'. Los adjuntos se bajan a");
            p("  <cwd>/.hiveflow/cards/<id>/raw; lo que anuncie con");
            p("  'HF_ATTACH: <ruta>' se sube a la card. A producción lo mueve una");
            p("  persona. /tickets sigue siendo el worker DevOps integrado");
            p("  (código → tests → PR).");
        }
        "remote" | "rc" | "control" => {
            p(&format!("  {B}Remote Control{R} {D}(controla esta terminal desde app.hiveflow.ai → Genius → Remote){R}"));
            p("    /remote control        Conectar (retoma el hilo en la nube de esta terminal)");
            p("    /remote control new    Conectar con una conversación nueva en la nube");
            p("    /remote control <id>   Conectar retomando una conversación concreta");
            p("    /remote stop           Desconectar");
            p("    /remote                Nodos ejecutores de tickets (status · setup · start)");
            p("");
            p("  Conectado, la terminal sigue 100% usable: lo que tecleas aquí y lo");
            p("  que manda la web caen en la MISMA conversación de Genius, y la web");
            p("  ve en vivo el streaming de pasos del agente.");
        }
        _ => ui::err(&format!("No hay ayuda para '{tp}'. Temas: tools · agent · new · resume · remote · worker · fix · tickets · intake · eval · review · deploy · llm · lang")),
    }
}

/// hf_help [tema]
pub fn help(args: &[String]) {
    if let Some(a) = args.first().filter(|a| !a.is_empty()) { help_topic(a); return; }
    if is_es() { help_es() } else { help_en() }
}

/// hf_help_en
pub fn help_en() {
    p("");
    p(&format!("  {B}First time?{R}  /tools → /install all → /tickets setup"));
    p(&format!("  {D}Detail for any command: /help <command>   ·   full guide: GUIA.md   ·   español: /lang es{R}"));
    p("");
    p(&format!("  {B}🔧 AI CLIs{R}"));
    p("  /tools              See the CLIs (claude, gemini, codex, aider)");
    p("  /install <tool|all> Install the missing ones");
    p("  /use <tool|auto>    Set the active CLI, or 'auto' (routing by task)");
    p("  /mode <auto|safe>   auto: they act on their own · safe: they ask for confirmation");
    p("  /route <text>       Preview which CLI the router would pick");
    p("  /health             Check that they respond");
    p("");
    if engine_loaded() {
        p(&format!("  {B}🐝 Distributed swarm{R} {D}(agents across devices){R}"));
        p("  /swarm              Swarm status (or /swarm help: full detail)");
        p("  /swarm wizard       Guided assistant to set up the swarm");
        p("  /swarm tool         Tools per swarm agent: list · choose <proj> <agent> · set");
        p("  /dashboard          Live swarm dashboard");
        p("");
        p(&format!("  {B}🤖 Autonomous development{R}"));
        p("  /prd                Generate a feature PRD (guided)");
        p("  /ralph              Autonomous loops: start · status · logs · stop");
        p("");
    }
    p(&format!("  {B}🎫 Support tickets → PR{R}"));
    p("  /tickets            List the support board's tickets");
    p("  /tickets setup      Configure API, kanban board and chat");
    p("  /fix <id>           Pipeline: understand → plan → branch → code →");
    p("                      tests → security/e2e → PR → notify → kanban");
    p("  /tickets watch      One agent pass (what the cron runs)");
    p("  /tickets cron on    🤖 Autonomous agent: works the tickets every 5 min");
    p("  /worker             🐝 YOUR boards: an agent per kanban with your playbook");
    p("  /tickets stats [d]  📊 PR acceptance rate, cost and where it fails");
    p("  /intake             📥 Other sources: prod alerts, tech debt, npm audit");
    p("  /eval               🧪 Test bench: does a change help or hurt?");
    p("  /review             👀 The agent reviews PRs opened by humans");
    p("  /deploy check       🚀 Did what got merged break production?");
    p("  /routing            🧭 Which CLI works best in each repo (learned)");
    p("  /loop trace <id>    🔁 Audit the loop: what it tried and verified");
    p("  /remote             🖥️  Run the tickets on nodes (this PC or another machine)");
    p("");
    p(&format!("  {B}🧵 Conversation{R} {D}(this prompt is one continuous thread){R}"));
    p("  /new [name]         New conversation (fresh id) · /resume [id]: pick one and continue");
    p("  /remote control     Drive this terminal from the web (Genius → Remote), same thread");
    p("");
    p(&format!("  {B}🤖 Native agent{R} {D}(own agentic engine, no external CLIs){R}"));
    p("  /agent [prompt]     With prompt: one-shot · without: interactive multi-turn");
    p("  /plan <task>        Plan mode: explores and proposes WITHOUT executing (read-only)");
    p("  /cost               Tokens the agent consumed this session");
    p("  /use native         Send ALL free text to the native agent");
    p("  /permissions        Tool allowlist (list · allow · deny · remove)");
    p("  /sessions           Agent sessions: list · show · resume · rm");
    p("  /skills             Skills (custom slash commands): list · show");
    p("  /hooks              Pre/post tool hooks: list · add · rm");
    p("  /mcp                MCP servers: list · add · connect · tools");
    p("");
    p(&format!("  {B}🤖 Your agent team{R} {D}(the Agents tab){R}"));
    p("  /agents [name]      List your agents · open a conversation");
    p("  /memory             What they know about you: list · add · edit · rm · mode");
    p("  /soul               Who they are (same subcommands) · /help memory");
    p("  /feed <agent>       What it posted for you · /ideas <agent> what it proposes · /goals <agent> what it tracks");
    p("  /proactive <agent>  Ideas every morning: on · off · --hour H");
    p("  /switch             Security master switch: status · off (only a person in the app turns it on)");
    p("  /mail <agent>       Its own email: inbox · read · send · reply · setup · trust");
    p("");
    p(&format!("  {B}💬 Direct API chat{R} {D}(no CLIs){R}"));
    p("  /llm                Choose provider (claude/chatgpt/gemini) + API key");
    p("  /ask <question>     One-off query to the configured provider");
    p("");
    p(&format!("  {B}👤 Account and session{R}"));
    p("  /status             Account, active tool, mode");
    p("  /login · /logout    Hiveflow account");
    p("  /update [check]     Update the CLI (git pull or npm, per install)");
    p("  /lang <en|es>       CLI language");
    p("  /help               This help");
    p("  /exit               Quit");
    p("");
    p(&format!("  {B}Everything else is a code request.{R} Examples:"));
    ui::dim("fix the login bug              → quick-fix   → codex/aider");
    ui::dim("document the API               → docs        → gemini");
    ui::dim("refactor the payments module   → refactor    → claude");
    p("");
}

/// hf_help_es
pub fn help_es() {
    p("");
    p(&format!("  {B}¿Primera vez?{R}  /tools → /install all → /tickets setup"));
    p(&format!("  {D}Detalle de cualquier comando: /help <comando>   ·   guía completa: GUIA.md   ·   English: /lang en{R}"));
    p("");
    p(&format!("  {B}🔧 CLIs de IA{R}"));
    p("  /tools              Ver los CLIs (claude, gemini, codex, aider)");
    p("  /install <tool|all> Instalar los que falten");
    p("  /use <tool|auto>    Fijar el CLI activo, o 'auto' (routing por tarea)");
    p("  /mode <auto|safe>   auto: actúan solos · safe: piden confirmación");
    p("  /route <texto>      Previsualizar qué CLI elegiría el router");
    p("  /health             Verificar que responden");
    p("");
    if engine_loaded() {
        p(&format!("  {B}🐝 Swarm distribuido{R} {D}(agentes en varios devices){R}"));
        p("  /swarm              Estado del swarm (o /swarm help: todo el detalle)");
        p("  /swarm wizard       Asistente guiado para montar el swarm");
        p("  /swarm tool         Tools por agente del swarm: list · choose <proy> <agente> · set");
        p("  /dashboard          Dashboard del swarm en vivo");
        p("");
        p(&format!("  {B}🤖 Desarrollo autónomo{R}"));
        p("  /prd                Generar un PRD de feature (guiado)");
        p("  /ralph              Loops autónomos: start · status · logs · stop");
        p("");
    }
    p(&format!("  {B}🎫 Tickets de soporte → PR{R}"));
    p("  /tickets            Listar tickets del tablero de soporte");
    p("  /tickets setup      Configurar API, tablero kanban y chat");
    p("  /fix <id>           Pipeline: entender → plan → rama → código →");
    p("                      tests → seguridad/e2e → PR → notificar → kanban");
    p("  /tickets watch      Una pasada del agente (lo que ejecuta el cron)");
    p("  /tickets cron on    🤖 Agente autónomo: cada 5 min trabaja los tickets");
    p("  /worker             🐝 TUS tableros: un agente por kanban con tu playbook");
    p("  /tickets stats [d]  📊 Tasa de aceptación de PRs, coste y dónde falla");
    p("  /intake             📥 Otras fuentes: alertas de prod, deuda técnica, npm audit");
    p("  /eval               🧪 Banco de pruebas: ¿mejora o empeora un cambio?");
    p("  /review             👀 El agente revisa los PRs abiertos por humanos");
    p("  /deploy check       🚀 ¿Lo mergeado rompió producción?");
    p("  /routing            🧭 Qué CLI funciona mejor en cada repo (aprendido)");
    p("  /loop trace <id>    🔁 Auditar el loop: qué intentó y qué verificó");
    p("  /remote             🖥️  Correr los tickets en nodos (esta PC u otra máquina)");
    p("");
    p(&format!("  {B}🧵 Conversación{R} {D}(este prompt es un hilo continuo){R}"));
    p("  /new [nombre]       Nueva conversación (id nuevo) · /resume [id]: elegir una y seguir");
    p("  /remote control     Controlar esta terminal desde la web (Genius → Remote), mismo hilo");
    p("");
    p(&format!("  {B}🤖 Agente nativo{R} {D}(motor agentic propio, sin CLIs externos){R}"));
    p("  /agent [prompt]     Con prompt: one-shot · sin prompt: modo interactivo multi-turn");
    p("  /plan <tarea>       Plan mode: explora y propone SIN ejecutar (solo lectura)");
    p("  /cost               Tokens consumidos por el agente en esta sesión");
    p("  /use native         Que TODO el texto libre vaya al agente nativo");
    p("  /permissions        Allowlist de tools (list · allow · deny · remove)");
    p("  /sessions           Sesiones del agente: list · show · resume · rm");
    p("  /skills             Skills (slash commands custom): list · show");
    p("  /hooks              Hooks pre/post tool: list · add · rm");
    p("  /mcp                Servers MCP: list · add · connect · tools");
    p("");
    p(&format!("  {B}🤖 Tu equipo de agentes{R} {D}(la pestaña Agentes){R}"));
    p("  /agents [nombre]    Lista tus agentes · abre una conversación");
    p("  /memory             Lo que saben de ti: list · add · edit · rm · mode");
    p("  /soul               Quiénes son (mismos subcomandos) · /help memory");
    p("  /feed <agente>      Lo que publicó para ti · /ideas <agente> lo que propone · /goals <agente> lo que sigue");
    p("  /proactive <agente> Ideas cada mañana: on · off · --hour H");
    p("  /switch             Interruptor maestro de seguridad: status · off (encender, solo una persona en la app)");
    p("  /mail <agente>      Su propio correo: bandeja · read · send · reply · setup · trust");
    p("");
    p(&format!("  {B}💬 Chat directo por API{R} {D}(sin CLIs){R}"));
    p("  /llm                Elegir proveedor (claude/chatgpt/gemini) + API key");
    p("  /ask <pregunta>     Consulta puntual al proveedor configurado");
    p("");
    p(&format!("  {B}👤 Cuenta y sesión{R}"));
    p("  /status             Cuenta, tool activo, modo");
    p("  /login · /logout    Cuenta Hiveflow");
    p("  /update [check]     Actualizar el CLI (git pull o npm, según instalación)");
    p("  /lang <en|es>       Idioma del CLI");
    p("  /help               Esta ayuda");
    p("  /exit               Salir");
    p("");
    p(&format!("  {B}Todo lo demás es una petición de código.{R} Ejemplos:"));
    ui::dim("arregla el bug del login        → quick-fix   → codex/aider");
    ui::dim("documenta la API               → docs        → gemini");
    ui::dim("refactoriza el módulo de pagos → refactor    → claude");
    p("");
}

/// hf_status
pub fn status() {
    println!();
    let method = auth::method();
    let mut tool = active_tool();
    if tool.is_empty() { tool = "auto".into(); }
    let mode = active_mode();
    let email = auth::email();
    let em = if email.is_empty() { String::new() } else { format!(" · {B}{email}{R}") };
    println!("  {} {}{}{R} ({}){em}", t("Account:", "Cuenta: "), ui::GREEN, t("authenticated", "autenticado"), if method.is_empty() { "api" } else { &method });
    let tsuf = if tool == "auto" { t(" — the router picks per task", " — el router elige por tarea") } else { String::new() };
    println!("  Tool:    {B}{tool}{R}{tsuf}");
    let msuf = if mode == "auto" { t(" — CLIs act without asking for confirmation", " — los CLIs actúan sin pedir confirmación") } else { t(" — CLIs ask for confirmation", " — los CLIs piden confirmación") };
    println!("  {} {B}{mode}{R}{msuf}", t("Mode:   ", "Modo:   "));
    println!("  {} {B}{}{R}", t("Lang:   ", "Idioma: "), i18n::lang());
    tools::tools_health();
    println!();
}

// ── Statusline ────────────────────────────────────────────────

/// hf_env_tag
pub fn env_tag() -> String { auth::env_tag() }

/// hf_status_line: [entorno] ruta ⎇ rama · modelo (proveedor) · 🧵 hilo
pub fn status_line() -> String {
    let pwd = crate::logical_cwd();
    let home = env("HOME");
    let path = if !home.is_empty() && pwd.starts_with(&home) { format!("~{}", &pwd[home.len()..]) } else { pwd };
    let branch = std::process::Command::new("git").args(["branch", "--show-current"]).stderr(std::process::Stdio::null()).output()
        .ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string()).unwrap_or_default();
    let provider = config::get_str(".llm.provider");
    let mut model = config::get_str(".llm.model");
    if provider == "hiveflow" { model = config::hiveflow_model(&model); }
    else if !provider.is_empty() && model.is_empty() { model = config::default_model(&provider); }
    let mut line = format!("  [{}] {path}", env_tag());
    if !branch.is_empty() { line.push_str(&format!(" ⎇ {branch}")); }
    if !model.is_empty() {
        line.push_str(&format!(" · {model}"));
        if !provider.is_empty() { line.push_str(&format!(" ({provider})")); }
    }
    let rs = agent::repl_session();
    if !rs.is_empty() { line.push_str(&format!(" · 🧵 {}", thread_suffix(&rs))); }
    let cols = crossterm::terminal::size().map(|(c, _)| c as usize).unwrap_or(120);
    line.chars().take(cols).collect()
}

/// `${HF_REPL_SESSION##*-}`
pub fn thread_suffix(s: &str) -> String { s.rsplit('-').next().unwrap_or(s).to_string() }

/// hf_status_line_draw: pinta la statusline debajo y vuelve a la línea de entrada.
fn status_line_draw() {
    if !std::io::stdout().is_terminal() { return; }
    print!("\n\x1b[K\x1b[2m{}\x1b[0m\r\x1b[A", status_line());
    let _ = std::io::stdout().flush();
}

/// hf_status_line_clear
fn status_line_clear() {
    if !std::io::stdout().is_terminal() { return; }
    print!("\r\x1b[K");
    let _ = std::io::stdout().flush();
}

// ── Lectura de teclas (paleta y selector) ─────────────────────

/// `read -r -s -n1`: un carácter. Con TTY lee del descriptor (modo crudo, con
/// espera opcional); sin TTY, del stdin con búfer compartido con el REPL.
struct Keys { tty: bool }

impl Keys {
    fn byte(&self, timeout_ms: Option<i32>) -> Option<u8> {
        if self.tty {
            crate::core::sys::tty_read_byte(timeout_ms)
        } else {
            let mut b = [0u8; 1];
            match std::io::stdin().read(&mut b) { Ok(1) => Some(b[0]), _ => None }
        }
    }
    /// Un carácter completo (UTF-8); "" = Enter (como `read -n1` con el delimitador).
    fn key(&self) -> Option<String> {
        let b = self.byte(None)?;
        if b == b'\n' || b == b'\r' { return Some(String::new()); }
        let extra = if b >= 0xF0 { 3 } else if b >= 0xE0 { 2 } else if b >= 0xC0 { 1 } else { 0 };
        let mut v = vec![b];
        for _ in 0..extra { if let Some(c) = self.byte(Some(1000)) { v.push(c); } }
        Some(String::from_utf8_lossy(&v).to_string())
    }
    /// `read -n2 -t 1` tras un ESC.
    fn esc_rest(&self) -> String {
        let mut s = String::new();
        for _ in 0..2 {
            match self.byte(Some(1000)) { Some(b) if b != b'\n' => s.push(b as char), _ => break }
        }
        s
    }
}

struct RawGuard(bool);
impl RawGuard {
    fn new() -> Self {
        let tty = std::io::stdin().is_terminal();
        if tty { let _ = crossterm::terminal::enable_raw_mode(); }
        RawGuard(tty)
    }
}
impl Drop for RawGuard {
    fn drop(&mut self) { if self.0 { let _ = crossterm::terminal::disable_raw_mode(); } }
}

/// Salida de la paleta: comando elegido o semilla para seguir escribiendo.
#[derive(Default, Debug, PartialEq)]
pub struct Palette { pub choice: String, pub seed: String }

fn palette_entries() -> Vec<(String, String)> {
    let e = |n: &str, en: &str, es: &str| (n.to_string(), t(en, es));
    vec![
        e("/help", "All commands and what they do", "Todos los comandos y qué hacen"),
        e("/agent", "Native agent: reads, edits and runs code", "Agente nativo: lee, edita y ejecuta código"),
        e("/new", "New conversation in this prompt (optional name)", "Nueva conversación en este prompt (nombre opcional)"),
        e("/resume", "Pick a past conversation and continue it", "Elegir una conversación pasada y continuarla"),
        e("/plan", "Explore and propose WITHOUT executing", "Explorar y proponer SIN ejecutar"),
        e("/llm", "Choose the agent's provider/model", "Elegir proveedor/modelo del agente"),
        e("/mode", "auto (acts alone) · safe (asks first)", "auto (actúa solo) · safe (pide confirmación)"),
        e("/use", "Set active tool: claude·gemini·codex·aider·native·auto", "Fijar tool activo: claude·gemini·codex·aider·native·auto"),
        e("/tools", "See installed AI CLIs", "Ver los AI CLIs instalados"),
        e("/install", "Install missing AI CLIs", "Instalar los AI CLIs que falten"),
        e("/route", "Preview which CLI the router would pick", "Previsualizar qué CLI elegiría el router"),
        e("/status", "Account, tool, mode and language", "Cuenta, tool, modo e idioma"),
        e("/sessions", "List/resume agent conversations", "Listar/reanudar conversaciones del agente"),
        e("/cost", "Tokens used this session", "Tokens usados en esta sesión"),
        e("/permissions", "Persistent tool allowlist", "Allowlist persistente de tools"),
        e("/skills", "Custom slash commands", "Slash commands custom"),
        e("/hooks", "Pre/post hooks per tool", "Hooks pre/post por tool"),
        e("/mcp", "Connect MCP servers", "Conectar servers MCP"),
        e("/worker", "Agents watching YOUR boards (playbook + cadence)", "Agentes vigilando TUS tableros (playbook + cadencia)"),
        e("/docs", "Sync the live Hiveflow API reference (for the agent)", "Sincronizar la referencia viva de la API (para el agente)"),
        e("/tickets", "Support tickets → PR pipeline", "Tickets de soporte → pipeline a PR"),
        e("/fix", "Resolve a ticket end to end", "Resolver un ticket de principio a fin"),
        e("/remote", "Remote Control: mirror this CLI in the web/app", "Remote Control: reflejar este CLI en la web/app"),
        e("/send", "Send a file (image/video/PDF) to the web conversation", "Enviar un archivo (imagen/video/PDF) a la conversación web"),
        e("/review", "Agent reviews human-opened PRs", "El agente revisa PRs abiertos por humanos"),
        e("/deploy", "Health checks of your endpoints", "Salud de tus endpoints"),
        e("/intake", "Feed tickets from alerts/debt/audit", "Alimentar tickets desde alertas/deuda/audit"),
        e("/eval", "Bench: does a change help or hurt?", "Banco de pruebas: ¿mejora o empeora?"),
        e("/routing", "Which CLI works best per repo", "Qué CLI funciona mejor por repo"),
        e("/loop", "Agentic loop stats and traces", "Stats y trazas de loops agénticos"),
        e("/health", "Check the AI CLIs respond", "Comprobar que los AI CLIs responden"),
        e("/swarm", "Distributed agents across devices", "Agentes distribuidos en devices"),
        e("/agents", "Your agent team: list · open a conversation", "Tu equipo de agentes: lista · abre una conversación"),
        e("/memory", "What your agents know about you: list · add · edit · rm · mode", "Lo que tus agentes saben de ti: list · add · edit · rm · mode"),
        e("/soul", "Who your agents are: list · add · edit · rm", "Quiénes son tus agentes: list · add · edit · rm"),
        e("/switch", "Security master switch: status · off", "Interruptor maestro de seguridad: status · off"),
        e("/feed", "An agent's Feed: posts · pin · rm", "El Feed de un agente: publicaciones · fijar · borrar"),
        e("/ideas", "An agent's Ideas: accept · dismiss · think", "Las Ideas de un agente: aceptar · descartar · pensar"),
        e("/goals", "An agent's Goals: add · done · drop · edit", "Las Goals de un agente: crear · completar · dejar · editar"),
        e("/proactive", "Ideas every morning: on · off · hour", "Ideas cada mañana: on · off · hora"),
        e("/mail", "An agent's email: inbox · read · send · reply · trust", "El correo de un agente: bandeja · leer · enviar · responder · confianza"),
        e("/dashboard", "Live swarm dashboard", "Dashboard del swarm en vivo"),
        e("/prd", "Generate a feature PRD", "Generar un PRD de feature"),
        e("/ralph", "Autonomous loops over a PRD", "Loops autónomos sobre un PRD"),
        e("/ask", "One-off question to the configured LLM", "Pregunta puntual al LLM configurado"),
        e("/update", "Update the CLI", "Actualizar el CLI"),
        e("/lang", "Language: en · es", "Idioma: en · es"),
        e("/login", "Connect your Hiveflow account", "Conectar tu cuenta Hiveflow"),
        e("/logout", "Sign out", "Cerrar sesión"),
        e("/exit", "Quit", "Salir"),
    ]
}

/// Filtro de la paleta: primero por prefijo (sin "/"), luego por subcadena.
pub fn palette_filter(entries: &[(String, String)], filter: &str) -> Vec<(String, String)> {
    let mut matches = vec![];
    let mut subs = vec![];
    for e in entries {
        let bare = e.0.strip_prefix('/').unwrap_or(&e.0);
        if filter.is_empty() || bare.starts_with(filter) { matches.push(e.clone()); }
        else if e.0.contains(filter) { subs.push(e.clone()); }
    }
    matches.extend(subs);
    matches
}

/// hf_palette: menú de comandos (flechas, filtro al teclear, Enter ejecuta, Esc cancela).
pub fn palette() -> Palette {
    let mut res = Palette::default();
    let entries = palette_entries();
    let keys = Keys { tty: std::io::stdin().is_terminal() };
    let _raw = RawGuard::new();
    let nl = if keys.tty { "\r\n" } else { "\n" };
    let mut out = std::io::stdout();
    let (mut filter, mut sel) = (String::new(), 0usize);
    let term_lines = crossterm::terminal::size().map(|(_, r)| r as i64).unwrap_or(24);
    let mut max_show: i64 = 10;
    if max_show > term_lines - 5 { max_show = term_lines - 5; }
    if max_show < 3 { max_show = 3; }
    let max_show = max_show as usize;
    let rows = max_show + 2;
    let _ = write!(out, "\x1b[?25l");
    for _ in 0..rows { let _ = write!(out, "{nl}"); }
    let _ = write!(out, "\x1b[{rows}A");
    loop {
        let matches = palette_filter(&entries, &filter);
        let total = matches.len();
        if sel >= total { sel = total.saturating_sub(1); }
        if sel >= max_show { sel = max_show - 1; }
        let _ = write!(out, "\r\x1b[K  \x1b[1m❯ /\x1b[0m\x1b[1m{filter}\x1b[0m{nl}");
        for i in 0..max_show {
            let _ = write!(out, "\x1b[K");
            if i < total {
                let (name, desc) = &matches[i];
                if i == sel { let _ = write!(out, "  \x1b[38;5;99m❯ {name:<13}\x1b[0m \x1b[2m{desc}\x1b[0m{nl}"); }
                else { let _ = write!(out, "    {name:<13} \x1b[2m{desc}\x1b[0m{nl}"); }
            } else { let _ = write!(out, "{nl}"); }
        }
        let _ = write!(out, "\x1b[K  \x1b[2m{}\x1b[0m", t("↑↓ move · enter run · tab/space add args · esc cancel · type to filter", "↑↓ mover · enter ejecutar · tab/espacio con args · esc cancelar · escribe para filtrar"));
        let _ = out.flush();
        let Some(key) = keys.key() else { break };
        match key.as_str() {
            "" => { if total > 0 { res.choice = matches[sel].0.clone(); } break; }
            " " => { res.seed = format!("/{filter} "); break; }
            "\t" => {
                res.seed = if total > 0 { format!("{} ", matches[sel].0) } else { format!("/{filter}") };
                break;
            }
            "\x1b" => match keys.esc_rest().as_str() {
                "[A" => { if sel > 0 { sel -= 1; } }
                "[B" => { sel += 1; }
                "" => break,
                _ => {}
            },
            "\x7f" | "\x08" => { filter.pop(); }
            "\x03" => break,
            k => {
                let c = k.chars().next().unwrap_or(' ');
                if k.chars().count() == 1 && !c.is_control() && k != "/" { filter.push_str(k); sel = 0; }
            }
        }
        let _ = write!(out, "\r\x1b[{}A", rows - 1);
    }
    let _ = write!(out, "\r\x1b[{}A\x1b[J\x1b[?25h", rows - 1);
    let _ = out.flush();
    res
}

// ── Tips ──────────────────────────────────────────────────────

static TIP_SHOWN: AtomicBool = AtomicBool::new(false);

const TIPS_EN: [&str; 14] = [
    "/help — see everything Hiveflow can do (or /help <command> for detail)",
    "/llm — choose the agent's model: your Hiveflow account or your own claude/chatgpt/gemini key",
    "shift+tab (or /mode safe) — make tools ask for confirmation before touching anything",
    "/use native — send everything to Hiveflow's own agent, no external CLIs needed",
    "/agent <task> — the native agent reads, edits and runs code by itself",
    "/plan <task> — explore and propose a plan WITHOUT executing anything",
    "/tools — see which AI CLIs you have · /install all installs the missing ones",
    "/sessions — list and resume the agent's previous conversations",
    "/cost — tokens the agent has consumed in this session",
    "/status — account, active tool, mode and language",
    "/update check — see if there's a new Hiveflow CLI version",
    "/lang es — cambia el CLI a español",
    "/permissions — persistent allowlist of what the agent can run",
    "/route <text> — preview which CLI the router would pick, without running it",
];
const TIPS_ES: [&str; 14] = [
    "/help — ver todo lo que Hiveflow puede hacer (o /help <comando> para detalle)",
    "/llm — elige el modelo del agente: tu cuenta Hiveflow o tu propia key de claude/chatgpt/gemini",
    "shift+tab (o /mode safe) — que los tools pidan confirmación antes de tocar nada",
    "/use native — que todo vaya al agente propio de Hiveflow, sin CLIs externos",
    "/agent <tarea> — el agente nativo lee, edita y ejecuta código él solo",
    "/plan <tarea> — explorar y proponer un plan SIN ejecutar nada",
    "/tools — ver qué AI CLIs tienes · /install all instala los que falten",
    "/sessions — listar y reanudar conversaciones previas del agente",
    "/cost — tokens que el agente ha consumido en esta sesión",
    "/status — cuenta, tool activo, modo e idioma",
    "/update check — ver si hay versión nueva del Hiveflow CLI",
    "/lang en — switch the CLI to English",
    "/permissions — allowlist persistente de lo que el agente puede ejecutar",
    "/route <texto> — previsualiza qué CLI elegiría el router, sin ejecutar",
];

/// hf_tip: la primera de la sesión siempre es /help; luego al azar.
pub fn tip() {
    let n = TIPS_EN.len();
    let idx = if !TIP_SHOWN.swap(true, Ordering::Relaxed) { 0 } else {
        let r = uuid::Uuid::new_v4().as_bytes()[0] as usize;
        (r % (n - 1)) + 1
    };
    let tip = if is_es() { TIPS_ES[idx] } else { TIPS_EN[idx] };
    println!();
    ui::dim(&format!("💡 {tip}"));
}

// ── /new y /resume ────────────────────────────────────────────

fn jq_tostring(v: &Value) -> String { match v { Value::String(s) => s.clone(), o => o.to_string() } }

/// Líneas que produce el `jq -r` de hf_session_transcript (antes del `while read`).
pub fn transcript_lines(messages: &Value) -> Vec<String> {
    let mut out = String::new();
    for m in messages.as_array().into_iter().flatten() {
        match m.get("role").and_then(Value::as_str) {
            Some("user") => match m.get("content") {
                Some(Value::String(s)) => { out.push('U'); out.push_str(s); out.push('\n'); }
                Some(Value::Array(a)) if a.iter().any(|x| x.get("type").and_then(Value::as_str) == Some("tool_result")) => {}
                c => { out.push('U'); out.push_str(&jq_tostring(c.unwrap_or(&Value::Null))); out.push('\n'); }
            },
            Some("assistant") => {
                if let Some(Value::Array(a)) = m.get("content") {
                    for x in a { if x.get("type").and_then(Value::as_str) == Some("text") { out.push('A'); out.push_str(&jq_tostring(x.get("text").unwrap_or(&Value::Null))); out.push('\n'); } }
                    for x in a { if x.get("type").and_then(Value::as_str) == Some("tool_use") { out.push('T'); out.push_str(&jq_tostring(x.get("name").unwrap_or(&Value::Null))); out.push('\n'); } }
                }
            }
            _ => {}
        }
    }
    out.split_terminator('\n').map(String::from).collect()
}

/// hf_session_transcript <id>: imprime el hilo completo (texto + tools).
pub fn session_transcript(id: &str) -> bool {
    let f = sessions::dir().join(id).join("messages.json");
    let Ok(s) = std::fs::read_to_string(&f) else { return false };
    println!();
    let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    for line in transcript_lines(&v) {
        let mut cs = line.chars();
        let first = cs.next();
        let rest: String = cs.collect();
        match first {
            Some('U') => println!("\x1b[38;5;51myou \u{276f}\x1b[0m {rest}"),
            Some('A') => { if !rest.is_empty() { println!("{rest}"); } }
            Some('T') => println!("  \x1b[38;5;99m\u{23fa}\x1b[0m \x1b[2m{rest}\x1b[0m"),
            _ => { if !line.is_empty() { println!("{line}"); } }
        }
    }
    println!();
    true
}

/// hf_agent_resume <id>: muestra el hilo y lo deja activo en el REPL.
pub fn agent_resume(id: &str) -> i32 {
    if !sessions::exists(id) {
        ui::err(&tr2(&format!("Session not found: {id} (see /resume)"), &format!("Sesión no encontrada: {id} (mira /resume)")));
        return 1;
    }
    session_transcript(id);
    agent::set_repl_session(id);
    ui::ok(&tr2(&format!("Conversation resumed: {B}{id}{R} — keep typing to continue it"), &format!("Conversación reanudada: {B}{id}{R} — sigue escribiendo para continuarla")));
    0
}

fn tr2(en: &str, es: &str) -> String { t(en, es) }

/// Filas del selector de /resume: (id, etiqueta) de las 15 sesiones más recientes (`ls -t`).
pub fn resume_rows() -> Vec<(String, String)> {
    let base = sessions::dir();
    let Ok(rd) = std::fs::read_dir(&base) else { return vec![] };
    let mut ents: Vec<(std::time::SystemTime, String)> = rd.flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.to_string();
            if n.starts_with('.') { return None; }
            let m = e.metadata().ok()?.modified().ok()?;
            Some((m, n))
        }).collect();
    ents.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut rows = vec![];
    for (_, id) in ents.into_iter().take(15) {
        let Ok(ms) = std::fs::read_to_string(base.join(&id).join("meta.json")) else { continue };
        let meta: Value = serde_json::from_str(&ms).unwrap_or(Value::Null);
        let field = |k: &str| match meta.get(k) { Some(Value::Null) | None | Some(Value::Bool(false)) => String::new(), Some(v) => jq_tostring(v) };
        let mut label = field("label");
        let turns = { let t = field("turn_count"); if t.is_empty() { "0".to_string() } else { t } };
        let updated: String = field("updated_at").chars().take(16).collect();
        if label.is_empty() {
            let msgs: Value = std::fs::read_to_string(base.join(&id).join("messages.json")).ok()
                .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
            label = msgs.as_array().into_iter().flatten()
                .filter(|m| m.get("role").and_then(Value::as_str) == Some("user"))
                .find_map(|m| m.get("content").and_then(Value::as_str).map(String::from))
                .map(|s| s.chars().take(46).collect()).unwrap_or_default();
        }
        let label = if label.is_empty() { "\\(empty\\)".to_string() } else { label };
        rows.push((id, format!("{label} · {turns}t · {updated}")));
    }
    rows
}

/// hf_resume_picker: selector de conversaciones (mismo patrón que la paleta).
pub fn resume_picker() -> i32 {
    let rows = resume_rows();
    if rows.is_empty() {
        ui::dim(&t("No conversations yet — /new starts one", "Aún no hay conversaciones — /new abre una"));
        return 0;
    }
    let keys = Keys { tty: std::io::stdin().is_terminal() };
    let _raw = RawGuard::new();
    let nl = if keys.tty { "\r\n" } else { "\n" };
    let mut out = std::io::stdout();
    let total = rows.len();
    let nrows = total + 2;
    let mut sel: i64 = 0;
    let _ = write!(out, "\x1b[?25l");
    for _ in 0..nrows { let _ = write!(out, "{nl}"); }
    let _ = write!(out, "\x1b[{nrows}A");
    loop {
        let _ = write!(out, "\r\x1b[K  \x1b[1m{}\x1b[0m{nl}", t("Resume a conversation", "Reanudar una conversación"));
        for (i, (id, label)) in rows.iter().enumerate() {
            let _ = write!(out, "\x1b[K");
            if i as i64 == sel { let _ = write!(out, "  \x1b[38;5;99m❯ {id}\x1b[0m \x1b[2m{label}\x1b[0m{nl}"); }
            else { let _ = write!(out, "    {id} \x1b[2m{label}\x1b[0m{nl}"); }
        }
        let _ = write!(out, "\x1b[K  \x1b[2m{}\x1b[0m", t("↑↓ move · enter open · esc cancel", "↑↓ mover · enter abrir · esc cancelar"));
        let _ = out.flush();
        let Some(key) = keys.key() else { break };
        match key.as_str() {
            "" => break,
            "\x1b" => match keys.esc_rest().as_str() {
                "[A" => { if sel > 0 { sel -= 1; } }
                "[B" => { if sel < total as i64 - 1 { sel += 1; } }
                "" => { sel = -1; break; }
                _ => {}
            },
            _ => {}
        }
        let _ = write!(out, "\r\x1b[{}A", nrows - 1);
    }
    let _ = write!(out, "\r\x1b[{}A\x1b[J\x1b[?25h", nrows - 1);
    let _ = out.flush();
    drop(_raw);
    if sel >= 0 { return agent_resume(&rows[sel as usize].0); }
    0
}

/// hf_mode_banner
pub fn mode_banner() {
    if active_mode() == "auto" {
        println!("  {}⏵⏵{R} {} {D}{}{R}", ui::HONEY, t("auto mode — tools act without asking", "modo auto — los tools actúan sin preguntar"), t("(shift+tab to switch)", "(shift+tab para cambiar)"));
    } else {
        println!("  {}⏸{R}  {} {D}{}{R}", ui::CYAN, t("safe mode — asks before mutating actions", "modo safe — pide confirmación antes de acciones mutantes"), t("(shift+tab to switch)", "(shift+tab para cambiar)"));
    }
}

fn toggle_mode() {
    if active_mode() == "auto" { config::set(".mode", "safe"); } else {
        config::set(".mode", "auto");
        ui::warn(&t("auto: the CLIs and /tickets will act with NO prompts (any command, any file). Your choice, your responsibility. shift+tab to go back.",
            "auto: los CLIs y /tickets actuarán SIN preguntar (cualquier comando, cualquier archivo). Tu decisión, bajo tu responsabilidad. shift+tab para volver."));
    }
}

/// hf_lang_cmd [en|es]
pub fn lang_cmd(arg: &str) -> i32 {
    match arg {
        "en" | "es" => {
            config::set(".lang", arg);
            i18n::set(arg);
            if arg == "es" { ui::ok("Idioma: español. Vuelve a inglés con /lang en"); } else { ui::ok("Language: English. Switch back with /lang es"); }
        }
        "" => println!("  {} {B}{}{R} · {}", t("Current language:", "Idioma actual:"), i18n::lang(), t("change it with /lang <en|es>", "cámbialo con /lang <en|es>")),
        _ => ui::err(&t("Usage: /lang <en|es>", "Uso: /lang <en|es>")),
    }
    0
}

// ── Contexto del hilo ─────────────────────────────────────────

/// Texto de un mensaje: el string, o los bloques `text` unidos por salto.
pub fn message_text(m: &Value) -> String {
    match m.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter(|x| x.get("type").and_then(Value::as_str) == Some("text"))
            .map(|x| jq_tostring(x.get("text").unwrap_or(&Value::Null))).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Últimos 6 intercambios del hilo como `role: texto`, recortado a ~4000 bytes.
pub fn context_of(messages: &Value) -> String {
    let items: Vec<String> = messages.as_array().into_iter().flatten()
        .filter(|m| matches!(m.get("role").and_then(Value::as_str), Some("user") | Some("assistant")))
        .filter(|m| m.get("content").map(|c| !c.is_null()).unwrap_or(false))
        .map(|m| (m.get("role").and_then(Value::as_str).unwrap_or("").to_string(), message_text(m)))
        .filter(|(_, c)| !c.is_empty())
        .map(|(r, c)| format!("{r}: {c}\n")).collect();
    let start = items.len().saturating_sub(6);
    let all: String = items[start..].concat();
    let b = all.as_bytes();
    let tail = if b.len() > 4000 { &b[b.len() - 4000..] } else { b };
    String::from_utf8_lossy(tail).trim_end_matches('\n').to_string()
}

/// hf_session_context: contexto del hilo para los CLIs externos (sin estado).
pub fn session_context() -> String {
    let sid = agent::repl_session();
    if sid.is_empty() { return String::new(); }
    let Ok(s) = sessions::load(&sid) else { return String::new() };
    serde_json::from_str::<Value>(&s).map(|v| context_of(&v)).unwrap_or_default()
}

/// hf_session_last_assistant <sid>: última respuesta del asistente (para el espejo).
pub fn session_last_assistant(sid: &str) -> String {
    let Ok(s) = sessions::load(sid) else { return String::new() };
    let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    v.as_array().into_iter().flatten().filter(|m| m.get("role").and_then(Value::as_str) == Some("assistant")).last()
        .map(message_text).unwrap_or_default()
}

/// _hf_native_turn: turno del agente nativo en el hilo del REPL + espejo.
fn native_turn(prompt: &str) -> i32 {
    if remote::mirror_active() { remote::bg(|| remote::rc_activity(true)); }
    let sid = agent::repl_session();
    let rc = agent::agent_turn(&sid, prompt);
    if !env_set("HF_RUN_FROM_RC") && remote::mirror_active() {
        let a = session_last_assistant(&sid);
        if !a.is_empty() { remote::bg(move || remote::rc_append("assistant", &a, "[]")); }
        remote::bg(|| remote::rc_activity(false));
    }
    rc
}

/// _hf_run_chrome: adorno de terminal. Con HF_RUN_FROM_RC va a /dev/tty (o a ninguna parte).
fn chrome(s: &str) {
    if env_set("HF_RUN_FROM_RC") { remote::tty_write(&format!("{s}\n")); } else { println!("{s}"); }
}

/// Quita códigos ANSI (`\x1b[…letra`) y retornos de carro, como el `sed` de bash.
pub fn strip_ansi_cr(s: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap());
    re.replace_all(s, "").replace('\r', "")
}

fn native_or_run(full: &str) -> i32 {
    if agent::repl_session_ensure("") { native_turn(full) } else { agent::run_to(full, &mut std::io::stdout()) }
}

/// Núcleo de hf_run_request (sin esperar los envíos en segundo plano).
pub fn run_request_inner(prompt: &str) -> i32 {
    let extra = env("HF_RUN_INSTRUCTIONS");
    let full = if extra.is_empty() { prompt.to_string() } else { format!("{prompt}\n\n{extra}") };
    let mut tool = active_tool();
    // Un CLI externo con -p no puede preguntar: en safe corre con la lista base
    // (leer, buscar, editar en esta carpeta); auto solo si el usuario lo eligió.
    let mode = if active_mode() == "auto" { "auto".to_string() } else { "list".to_string() };
    if tool == "native" { return native_or_run(&full); }
    if tool.is_empty() || tool == "auto" {
        let tt = router::infer_task_type(prompt);
        let Some(sel) = router::route(tt) else {
            ui::err(&t("No CLI installed and no API key for the native agent. Use /install all or /llm", "No hay ningún CLI instalado ni API key para el agente nativo. Usa /install all o /llm"));
            return 1;
        };
        tool = sel;
        chrome(&format!("  {}›{R} {} → {B}{tool}{R}", ui::CYAN, tr2(&format!("Router: task '{tt}'"), &format!("Router: tarea '{tt}'"))));
        if tool == "native" { return native_or_run(&full); }
    } else if !tools::tool_installed(&tool) {
        ui::err(&tr2(&format!("The active tool '{tool}' is not installed. /install {tool}  or  /use auto"), &format!("El tool activo '{tool}' no está instalado. /install {tool}  o  /use auto")));
        return 1;
    }
    let mut run_prompt = prompt.to_string();
    agent::repl_session_ensure("");
    let ctx = session_context();
    if !ctx.is_empty() {
        run_prompt = format!("[Previous conversation in this session — continue it naturally and reply ONLY to the last user message]\n{ctx}\n\nuser: {prompt}");
    }
    if !extra.is_empty() { run_prompt = format!("{run_prompt}\n\n{extra}"); }
    chrome(&format!("  {D}$ {}{R}", tools::tool_cmd(&tool, prompt, &mode).unwrap_or_default()));
    if !ctx.is_empty() {
        let n = ctx.lines().filter(|l| !l.is_empty()).count();
        chrome(&format!("  {D}  {}{R}", tr2(&format!("(+ thread context: {n} lines)"), &format!("(+ contexto del hilo: {n} líneas)"))));
    }
    let cmd = tools::tool_cmd(&tool, &run_prompt, &mode).unwrap_or_default();
    chrome("");
    let mut scrub = String::new();
    let exported = agent::exported_env();
    let mut unset: Vec<String> = exported.clone();
    if !exported.is_empty() { scrub = format!("unset {};", exported.join(" ")); }
    if tool == "claude" && env("HIVEFLOW_CLAUDE_ENV_KEY") != "1" {
        scrub = format!("{scrub} unset ANTHROPIC_API_KEY ANTHROPIC_MESSAGES_URL;");
        unset.extend(["ANTHROPIC_API_KEY".to_string(), "ANTHROPIC_MESSAGES_URL".to_string()]);
    }
    let script = format!("( {scrub} {cmd} )");
    // unix: la línea por bash, como siempre. Windows: el CLI directo (sin bash).
    let process = |merge_stderr: bool| -> Option<std::process::Command> {
        if cfg!(windows) {
            let mut c = tools::tool_command(&tool, &run_prompt, &mode)?;
            for k in &unset { c.env_remove(k); }
            Some(c)
        } else {
            let mut c = std::process::Command::new("bash");
            c.arg("-c").arg(if merge_stderr { format!("{script} 2>&1") } else { script.clone() });
            Some(c)
        }
    };
    let rc;
    let out_tty = std::io::stdout().is_terminal();
    if out_tty && !env_set("HIVEFLOW_NO_SPINNER") {
        if remote::mirror_active() { remote::bg(|| remote::rc_activity(true)); }
        let (code, raw) = run_with_spinner(process(false), &tool);
        rc = code;
        print!("{raw}");
        let _ = std::io::stdout().flush();
        record_exchange(prompt, &raw, &tool);
    } else {
        let (code, raw) = run_tee(process(true));
        rc = code;
        record_exchange(prompt, &raw, &tool);
    }
    chrome("");
    if rc == 0 {
        chrome(&format!("  {}✓{R} {}", ui::GREEN, tr2(&format!("{tool} finished (exit 0)"), &format!("{tool} terminó (exit 0)"))));
    } else {
        ui::warn(&tr2(&format!("{tool} exited with code {rc}"), &format!("{tool} salió con código {rc}")));
    }
    rc
}

/// El hilo del REPL también registra lo que hacen los CLIs externos (+ espejo).
fn record_exchange(prompt: &str, raw: &str, tool: &str) {
    let clean = strip_ansi_cr(raw).trim_end_matches('\n').to_string();
    if agent::repl_session_ensure("") {
        agent::session_append_exchange(&agent::repl_session(), prompt, &clean, tool);
    }
    if !env_set("HF_RUN_FROM_RC") && remote::mirror_active() {
        let c = clean.clone();
        remote::bg(move || remote::rc_append("assistant", &c, "[]"));
        remote::bg(|| remote::rc_activity(false));
    }
}

/// `eval "( … )" 2>&1 | tee archivo`: la salida se ve en vivo y además se captura.
/// unix: el `2>&1` va en el script de bash. Windows: stdout y stderr al mismo pipe.
fn run_tee(cmd: Option<std::process::Command>) -> (i32, String) {
    use std::process::Stdio;
    let Some(mut cmd) = cmd else { return (127, String::new()) };
    if cfg!(windows) {
        let Ok((r, w)) = std::io::pipe() else { return (127, String::new()) };
        let Ok(w2) = w.try_clone() else { return (127, String::new()) };
        cmd.stdout(w).stderr(w2);
        let child = cmd.spawn();
        drop(cmd); // cierra nuestras copias del extremo de escritura: EOF al morir el hijo
        let Ok(mut child) = child else { return (127, String::new()) };
        let buf = tee_to_stdout(r);
        let rc = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        return (rc, String::from_utf8_lossy(&buf).to_string());
    }
    let mut child = match cmd.stdout(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(_) => return (127, String::new()),
    };
    let buf = match child.stdout.take() { Some(so) => tee_to_stdout(so), None => Vec::new() };
    let rc = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    (rc, String::from_utf8_lossy(&buf).to_string())
}

/// Copia `r` a stdout en vivo y devuelve todo lo leído.
fn tee_to_stdout(mut r: impl Read) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut out = std::io::stdout();
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => { let _ = out.write_all(&chunk[..n]); let _ = out.flush(); buf.extend_from_slice(&chunk[..n]); }
        }
    }
    buf
}

/// Spinner mientras el CLI trabaja (solo TTY): la salida va a un archivo y se muestra al final.
fn run_with_spinner(cmd: Option<std::process::Command>, tool: &str) -> (i32, String) {
    use std::process::Stdio;
    let Some(mut cmd) = cmd else { return (127, String::new()) };
    let Ok(tmp) = tempfile::NamedTempFile::new() else { return (1, String::new()) };
    let (Ok(o), Ok(e)) = (tmp.reopen(), tmp.reopen()) else { return (1, String::new()) };
    let label = tr2(&format!("{tool} is working… (esc/ctrl+c to cancel)"), &format!("{tool} está trabajando… (esc/ctrl+c para cancelar)"));
    let mut child = match cmd.stdout(Stdio::from(o)).stderr(Stdio::from(e)).spawn() {
        Ok(c) => c,
        Err(_) => return (127, String::new()),
    };
    // Ctrl+C mata al CLI (mismo grupo de procesos) y no al REPL, como el trap de bash.
    let sigint = crate::core::sys::IgnoreSigint::new();
    let frames: Vec<char> = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".chars().collect();
    let t0 = std::time::Instant::now();
    let mut i = 0usize;
    let rc = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(130),
            Ok(None) => {}
            Err(_) => break 1,
        }
        print!("\r  \x1b[38;5;99m{}\x1b[0m \x1b[2m{label} {}s\x1b[0m ", frames[i % 10], t0.elapsed().as_secs());
        let _ = std::io::stdout().flush();
        i += 1;
        std::thread::sleep(std::time::Duration::from_millis(120));
    };
    drop(sigint);
    print!("\r\x1b[K");
    let out = std::fs::read(tmp.path()).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    (rc, out)
}

/// hf_run_request <prompt>: ejecuta una petición de código con el tool activo o el router.
/// Punto de entrada de `-p`: espera a que terminen los envíos al espejo.
pub fn run_request(args: &[String]) -> i32 {
    let rc = run_request_inner(&args.join(" "));
    remote::join_bg();
    rc
}

/// hf_split_shell_words: palabras con comillas; None = comilla sin cerrar.
pub fn split_shell_words(input: &str) -> Option<Vec<String>> { agents::split_shell_words(input) }

/// hf_handle_slash <línea>: despacha un /comando. 42 = salir del REPL.
pub fn handle_slash(line: &str) -> i32 {
    let cmd = line.split(' ').next().unwrap_or("").to_string();
    let rest = &line[cmd.len()..];
    let args = rest.strip_prefix(' ').unwrap_or(rest).to_string();
    let w = words(&args);
    let unclosed = |a: &str| ui::err(&tr2(&format!("Unclosed quote in: {a}"), &format!("Comilla sin cerrar en: {a}")));
    match cmd.as_str() {
        "/help" | "/h" | "/?" => help(&w),
        "/lang" => { lang_cmd(w.first().map(String::as_str).unwrap_or("")); }
        "/tools" => tools::tools_list(),
        "/install" => { tools::tool_install(if args.is_empty() { "all" } else { &args }); }
        "/use" => match args.as_str() {
            "auto" => { config::set(".tool", "auto"); ui::ok(&t("Tool: auto (routing by task)", "Tool: auto (routing por tarea)")); }
            "native" => {
                if agent::available() {
                    config::set(".tool", "native");
                    let b = tools_banner();
                    ui::ok(&tr2(&format!("Active tool: native agent (tools: {b})"), &format!("Tool activo: agente nativo (tools: {b})")));
                } else {
                    ui::err(&t("The native agent needs a provider + API key. Configure it with /llm", "El agente nativo necesita proveedor + API key. Configúralo con /llm"));
                }
            }
            "claude" | "gemini" | "codex" | "aider" => {
                if tools::tool_installed(&args) {
                    config::set(".tool", &args);
                    ui::ok(&tr2(&format!("Active tool: {args}"), &format!("Tool activo: {args}")));
                } else {
                    ui::err(&tr2(&format!("'{args}' is not installed. /install {args}"), &format!("'{args}' no está instalado. /install {args}")));
                }
            }
            _ => ui::err(&t("Usage: /use <claude|gemini|codex|aider|native|auto>", "Uso: /use <claude|gemini|codex|aider|native|auto>")),
        },
        "/mode" => match args.as_str() {
            "auto" | "safe" => {
                if args == "auto" && active_mode() != "auto" { toggle_mode(); } else { config::set(".mode", &args); }
                mode_banner();
            }
            "toggle" => { toggle_mode(); mode_banner(); }
            _ => ui::err(&t("Usage: /mode <auto|safe|toggle>", "Uso: /mode <auto|safe|toggle>")),
        },
        "/route" => {
            if args.is_empty() {
                ui::err(&t("Usage: /route <task description>", "Uso: /route <descripción de la tarea>"));
            } else {
                let tt = router::infer_task_type(&args);
                let sel = router::route(tt).unwrap_or_else(|| t("none installed", "ninguno instalado"));
                println!("  '{args}' → {} {B}{tt}{R} → tool {B}{sel}{R}", t("task", "tarea"));
            }
        }
        "/health" => tools::tools_health(),
        "/status" => status(),
        "/agents" => { agents::cmd(&w); }
        "/switch" => match split_shell_words(&args) {
            Some(ws) => { crate::core::switch::cmd(&ws); }
            None => unclosed(&args),
        },
        "/memory" | "/soul" => match split_shell_words(&args) {
            Some(ws) => {
                let mut a = vec![];
                if cmd == "/soul" { a.push("--soul".to_string()); }
                a.extend(ws);
                memory::cmd(&a);
            }
            None => unclosed(&args),
        },
        "/feed" | "/ideas" | "/goals" | "/proactive" | "/mail" => match split_shell_words(&args) {
            Some(ws) => {
                match cmd.as_str() {
                    "/feed" => tabs::feed_cmd(&ws),
                    "/ideas" => tabs::ideas_cmd(&ws),
                    "/goals" => tabs::goals_cmd(&ws),
                    "/proactive" => tabs::proactive_cmd(&ws),
                    _ => mail::cmd(&ws),
                };
            }
            None => unclosed(&args),
        },
        "/swarm" => {
            if args.is_empty() { engine::dispatch(&["status".to_string()]); }
            else if let Some(ws) = split_shell_words(&args) { engine::dispatch(&ws); }
            else { ui::err(&t("Unclosed quote or escape in /swarm command.", "Comilla o escape sin cerrar en el comando /swarm.")); }
        }
        "/dashboard" | "/prd" => { let mut a = vec![cmd[1..].to_string()]; a.extend(w); engine::dispatch(&a); }
        "/ralph" => { let mut a = vec!["ralph".to_string()]; a.extend(if args.is_empty() { vec!["help".to_string()] } else { w }); engine::dispatch(&a); }
        "/worker" | "/workers" => { workers::cmd(&w); }
        "/docs" => {
            if agent::docs_sync(!args.is_empty()) {
                ui::ok(&t("API reference synced from the backend (live-generated)", "Referencia de la API sincronizada del backend (generada en vivo)"));
            } else {
                ui::warn(&t("Could not sync now — using cached copy if any", "No se pudo sincronizar ahora — se usa la copia cacheada si existe"));
            }
            let f = config::dir().join("api-reference.md");
            if f.is_file() {
                let n = std::fs::read(&f).map(|b| b.iter().filter(|&&c| c == b'\n').count()).unwrap_or(0);
                let hm = std::fs::metadata(&f).and_then(|m| m.modified()).ok()
                    .map(|m| chrono::DateTime::<chrono::Local>::from(m).format("%H:%M").to_string()).unwrap_or_default();
                ui::dim(&format!("  {} · {n} lines · {hm}", f.display()));
                ui::dim(&t("The native agent reads it automatically when operating the Hiveflow API", "El agente nativo la lee automáticamente al operar la API de Hiveflow"));
            }
        }
        "/tickets" => {
            match args.as_str() {
                "setup" | "config" => { tickets::tickets_setup(); }
                "watch" => { tickets::tickets_watch(); }
                "sync" => { tickets::tickets_sync(); }
                a if a.starts_with("stats") => { metrics::metrics_reconcile(); metrics::report(&words(&a[5..])); }
                a if a.starts_with("cron") => { tickets::cron(&words(&a[4..])); }
                _ => { tickets::tickets_list(); }
            }
        }
        "/fix" => { tickets::fix(&w); }
        "/intake" => { intake::cmd(&w); }
        "/eval" => { eval::cmd(&w); }
        "/deploy" => { deploy::cmd(&w); }
        "/review" => { review::cmd(&w); }
        "/routing" => { metrics::adaptive_report(); }
        "/loop" => { loops::cmd(&w); }
        "/remote" => { remote::cmd(&w); }
        "/send" | "/file" => { remote::rc_send(&args); }
        "/agent" => { if !args.is_empty() { agent::run(&[args.clone()]); } else { agent::repl(&[]); } }
        "/new" => {
            agent::set_repl_session("");
            if agent::repl_session_ensure(&args) {
                let id = agent::repl_session();
                let lab = if args.is_empty() { String::new() } else { format!(" ({args})") };
                ui::ok(&tr2(&format!("New conversation: {B}{id}{R}{lab}"), &format!("Nueva conversación: {B}{id}{R}{lab}")));
                ui::dim(&t("free text continues it (native agent keeps the whole thread)", "el texto libre la continúa (el agente nativo mantiene todo el hilo)"));
                remote::attach_thread();
            } else {
                ui::err(&t("Could not create the conversation.", "No se pudo crear la conversación."));
            }
        }
        "/resume" => {
            if !args.is_empty() { agent_resume(&args); } else { resume_picker(); }
            remote::attach_thread();
        }
        "/plan" => { agent::plan(&[args.clone()]); }
        "/cost" => agent::cost(),
        "/permissions" => { permissions::cli(&w); }
        "/hooks" => { hooks::cli(&w); }
        "/mcp" => { mcp_client::cli(&w); }
        "/skills" => { skills::cli(&w); }
        "/sessions" => {
            if let Some(id) = args.strip_prefix("resume ") { agent::repl(&[id.to_string()]); } else { sessions::cli(&w); }
        }
        "/llm" => { llm::setup(); }
        "/ask" => { if args.is_empty() { ui::err(&t("Usage: /ask <question>", "Uso: /ask <pregunta>")); } else { llm::ask(&args); } }
        "/env" => { auth::env_cmd(&w); }
        "/login" => { auth::login(); }
        "/logout" => auth::logout(),
        "/update" => { update::update_cmd(&w); }
        "/exit" | "/quit" | "/q" => return 42,
        _ => ui::err(&tr2(&format!("Unknown command: {cmd} — see /help"), &format!("Comando desconocido: {cmd} — mira /help"))),
    }
    let _ = std::io::stdout().flush();
    0
}

// ── Lector de líneas ──────────────────────────────────────────

/// Resultado de leer una línea: texto, o fin de la entrada (EOF / Ctrl+D).
pub enum Line { Text(String), Eof }

/// Sin TTY: `IFS= read -r línea` (una última línea sin salto cuenta como EOF).
pub fn read_plain_line() -> Line {
    let mut buf = Vec::new();
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    match std::io::BufRead::read_until(&mut lock, b'\n', &mut buf) {
        Ok(0) | Err(_) => Line::Eof,
        Ok(_) => {
            if buf.last() != Some(&b'\n') { return Line::Eof; }
            buf.pop();
            Line::Text(String::from_utf8_lossy(&buf).to_string())
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Interrupt { None, Palette, Toggle }

struct TtyEditor {
    rl: rustyline::Editor<(), rustyline::history::DefaultHistory>,
    why: std::sync::Arc<std::sync::Mutex<(Interrupt, String)>>,
}

struct KeyHook { kind: Interrupt, why: std::sync::Arc<std::sync::Mutex<(Interrupt, String)>> }

impl rustyline::ConditionalEventHandler for KeyHook {
    fn handle(&self, _evt: &rustyline::Event, _n: rustyline::RepeatCount, _positive: bool, ctx: &rustyline::EventContext) -> Option<rustyline::Cmd> {
        if self.kind == Interrupt::Palette && !ctx.line().is_empty() { return None; }
        *self.why.lock().unwrap() = (self.kind, ctx.line().to_string());
        Some(rustyline::Cmd::Interrupt)
    }
}

impl TtyEditor {
    fn new() -> Option<Self> {
        use rustyline::{EventHandler, KeyCode, KeyEvent, Modifiers};
        let mut rl = rustyline::Editor::<(), rustyline::history::DefaultHistory>::new().ok()?;
        let why = std::sync::Arc::new(std::sync::Mutex::new((Interrupt::None, String::new())));
        rl.bind_sequence(KeyEvent(KeyCode::Char('/'), Modifiers::NONE), EventHandler::Conditional(Box::new(KeyHook { kind: Interrupt::Palette, why: why.clone() })));
        rl.bind_sequence(KeyEvent(KeyCode::BackTab, Modifiers::NONE), EventHandler::Conditional(Box::new(KeyHook { kind: Interrupt::Toggle, why: why.clone() })));
        Some(TtyEditor { rl, why })
    }

    /// hf_read_line con TTY.
    fn read(&mut self) -> Line {
        use rustyline::error::ReadlineError;
        let mut initial = String::new();
        loop {
            status_line_draw();
            let prompt = prompt_label();
            *self.why.lock().unwrap() = (Interrupt::None, String::new());
            let r = if initial.is_empty() { self.rl.readline(&prompt) } else { self.rl.readline_with_initial(&prompt, (&initial, "")) };
            initial.clear();
            match r {
                Ok(l) => { status_line_clear(); return Line::Text(l); }
                Err(ReadlineError::Eof) => { status_line_clear(); return Line::Eof; }
                Err(ReadlineError::Interrupted) => {
                    let (why, stash) = self.why.lock().unwrap().clone();
                    match why {
                        Interrupt::Toggle => {
                            print!("\x1b[A\r\x1b[J");
                            toggle_mode();
                            mode_banner();
                            initial = stash;
                        }
                        Interrupt::Palette => {
                            print!("\x1b[A\r\x1b[J");
                            let _ = std::io::stdout().flush();
                            let pal = palette();
                            if !pal.choice.is_empty() {
                                println!("{prompt}{}", pal.choice);
                                return Line::Text(pal.choice);
                            }
                            initial = pal.seed;
                        }
                        Interrupt::None => {
                            // Ctrl+C en el prompt: restaurar la terminal y salir (trap INT de bash).
                            println!();
                            std::process::exit(130);
                        }
                    }
                }
                Err(_) => return Line::Eof,
            }
        }
    }
}

/// hf_repl: el bucle principal.
pub fn repl(_args: &[String]) -> i32 {
    ui::dim(&t("Type /help to see the commands, or just describe the code you need.", "Escribe /help para ver los comandos, o directamente qué código necesitas."));
    ui::dim(&t("shift+tab: switch auto ⇄ safe mode · \"/\" + enter: command menu", "shift+tab: cambiar modo auto ⇄ safe · \"/\" + enter: menú de comandos"));
    println!();
    let mut editor = if std::io::stdin().is_terminal() { TtyEditor::new() } else { None };
    loop {
        let _ = std::io::stdout().flush();
        let line = match editor.as_mut() {
            Some(ed) => ed.read(),
            None => read_plain_line(),
        };
        let Line::Text(line) = line else { break };
        if line.is_empty() { continue; }
        if let Some(ed) = editor.as_mut() { let _ = ed.rl.add_history_entry(line.as_str()); }
        crate::core::api::switch_reset(); // el aviso del interruptor maestro sale una vez por comando
        // Espejo activo: lo que se teclea aquí también va al hilo (los slash son plomería local).
        if remote::mirror_active() && !line.starts_with('/') {
            let l = line.clone();
            remote::bg(move || remote::rc_append("user", &l, "[]"));
        }
        if line == "/" {
            let pal = palette();
            if !pal.choice.is_empty() {
                println!("{}{}", prompt_label(), pal.choice);
                if handle_slash(&pal.choice) == 42 { break; }
            }
        } else if line.starts_with('/') {
            if handle_slash(&line) == 42 { break; }
        } else {
            run_request_inner(&line);
            tip();
        }
    }
    // Al salir, el espejo se detiene para que la web lo vea desconectado.
    if remote::mirror_active() { remote::rc_stop(true); }
    remote::join_bg();
    println!();
    ui::dim(&t("See you soon 🐝", "Hasta pronto 🐝"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transcript_and_context() {
        let m = json!([
            {"role":"user","content":"hola"},
            {"role":"assistant","content":[{"type":"text","text":"uno\nTodo bien"},{"type":"tool_use","name":"read_file"}]},
            {"role":"user","content":[{"type":"tool_result","content":"x"}]},
            {"role":"assistant","content":"[via claude]\nok"}
        ]);
        assert_eq!(transcript_lines(&m), vec!["Uhola", "Auno", "Todo bien", "Tread_file"]);
        assert_eq!(context_of(&m), "user: hola\nassistant: uno\nTodo bien\nassistant: [via claude]\nok");
        let many: Vec<Value> = (0..10).map(|i| json!({"role":"user","content":format!("m{i}")})).collect();
        assert_eq!(context_of(&Value::Array(many)), "user: m4\nuser: m5\nuser: m6\nuser: m7\nuser: m8\nuser: m9");
    }

    #[test]
    fn palette_filter_prefix_then_substring() {
        let e = palette_entries();
        let st: Vec<String> = palette_filter(&e, "st").into_iter().map(|x| x.0).collect();
        assert_eq!(st[0], "/status");
        assert!(st.contains(&"/install".to_string()));
        assert!(st.iter().position(|x| x == "/status").unwrap() < st.iter().position(|x| x == "/install").unwrap());
        assert_eq!(palette_filter(&e, "").len(), e.len());
    }

    #[test]
    fn words_and_suffix() {
        assert_eq!(words("  a  b\tc "), vec!["a", "b", "c"]);
        assert_eq!(thread_suffix("20261203101010-abcd1234"), "abcd1234");
        assert_eq!(strip_ansi_cr("\x1b[1;31mrojo\x1b[0m\r\n"), "rojo\n");
    }
}
