//! Port of tests/test_brain_cli.sh (hiveflow brain) against the same fake backend
//! (tests/parity/cases/account/servers/brain.py).
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use util::*;

#[test]
fn brain_cli_suite() {
    let e = Env::new("brain");

    // ── ls ──
    let o = e.run(&["brain", "ls"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "GET /api/brain/notes?scope=all&limit=50");
    assert_eq!(e.last()["auth"], "Bearer hf_test");
    assert!(e.last()["org"].is_null());
    has(&o, "clients/acme — Acme · 2026-12-01 · #client");
    has(&o, "ideas — Ideas · 2026-12-03 · private");
    has(&o, "4 notes");
    let o = e.run(&["brain", "ls", "clients"]);
    assert_eq!(e.last_path(), "/api/brain/notes?folder=clients&scope=all&limit=50");
    has(&o, "Brain · clients/");
    hasnt(&o, "people/ana");
    e.run(&["brain", "ls", "--tag", "client"]);
    assert_eq!(e.last_path(), "/api/brain/notes?tag=client&scope=all&limit=50");
    e.run(&["brain", "ls", "--private", "--limit", "1"]);
    assert_eq!(e.last_path(), "/api/brain/notes?scope=private&limit=1");
    let o = e.run(&["brain", "ls", "--limit", "2"]);
    has(&o, "More: hiveflow brain ls --cursor c2");
    e.run(&["brain", "ls", "--cursor", "c2"]);
    assert_eq!(e.last_path(), "/api/brain/notes?scope=all&limit=50&cursor=c2");
    let o = e.run(&["brain", "ls", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["notes"][0]["slug"], "clients/acme");
    assert_eq!(e.run(&["brain", "ls", "--limit", "abc"]).rc, 1);
    assert_eq!(e.run(&["brain", "ls", "--scope", "everything"]).rc, 1);
    e.run_with(&["brain", "ls"], &[("HIVEFLOW_ORG_ID", "org123")], None);
    assert_eq!(e.last()["org"], "org123");

    // ── search ──
    let o = e.run(&["brain", "search", "new", "clients"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_path(), "/api/brain/search?q=new%20clients&limit=20");
    has(&o, "processes/onboarding — Onboarding");
    has(&o, "     Steps for new clients.");
    has(&o, "1 results");
    has(&e.run(&["brain", "search", "zzz"]), "Nothing in the Brain matches \"zzz\"");
    assert_eq!(e.run(&["brain", "search"]).rc, 1);

    // ── read ──
    let o = e.run(&["brain", "read", "processes/onboarding"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "GET /api/brain/notes/processes/onboarding");
    has(&o, "processes/onboarding · organization · updated 2026-12-01");
    has(&o, "Steps for new clients. Owner: [[people/ana]].");
    has(&o, "Links: people/ana");
    has(&o, "Backlinks: clients/acme (Acme)");
    let o = e.run(&["brain", "read", "processes/onboarding", "--raw"]);
    assert_eq!(o.stdout, "Steps for new clients. Owner: [[people/ana]].\n");
    e.run(&["brain", "read", "ideas", "--private"]);
    assert_eq!(e.last_path(), "/api/brain/notes/ideas?scope=private");
    let o = e.run(&["brain", "read", "/clients/acme/", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["note"]["title"], "Acme");
    let o = e.run(&["brain", "read", "Mi nota"]);
    assert_eq!(e.last_path(), "/api/brain/notes/Mi%20nota");
    assert_eq!(o.rc, 1);
    has(&o, "Note not found");
    assert_eq!(e.run(&["brain", "read"]).rc, 1);

    // ── write ──
    let note = e.path("note.md");
    std::fs::write(&note, "# Pricing\nSee [[clients/acme]].\n").unwrap();
    let o = e.run(&["brain", "write", "sales/pricing", "--file", note.to_str().unwrap(), "--title", "Pricing", "--tags", "sales, money"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "PUT /api/brain/notes/sales/pricing");
    assert_eq!(e.last_body(), r##"{"title":"Pricing","body":"# Pricing\nSee [[clients/acme]].\n","tags":["sales","money"]}"##);
    has(&o, "Saved sales/pricing");
    let o = e.run_with(&["brain", "write", "Diario Personal", "--private"], &[], Some("from stdin"));
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_body(), r#"{"body":"from stdin","visibility":"private"}"#);
    has(&o, "Saved diario-personal (private)");
    let o = e.run(&["brain", "write", "sales/x", "--file", e.path("nope.md").to_str().unwrap()]);
    assert_eq!(o.rc, 1);
    has(&o, "File not found");
    std::fs::write(e.path("empty.md"), "").unwrap();
    assert_eq!(e.run(&["brain", "write", "sales/x", "--file", e.path("empty.md").to_str().unwrap()]).rc, 1);
    std::fs::write(e.path("big.md"), "a".repeat(204_801)).unwrap();
    let o = e.run(&["brain", "write", "sales/x", "--file", e.path("big.md").to_str().unwrap()]);
    assert_eq!(o.rc, 1);
    has(&o, "over 200 KB");
    assert_eq!(e.run(&["brain", "write"]).rc, 1);

    // ── rm ──
    assert_eq!(e.run(&["brain", "rm", "sales/pricing"]).rc, 1, "no answer cancels");
    assert_eq!(e.last_method(), "PUT");
    let o = e.run_with(&["brain", "rm", "sales/pricing"], &[], Some("y\n"));
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "DELETE /api/brain/notes/sales/pricing");
    has(&o, "Note sales/pricing deleted");
    e.run(&["brain", "rm", "diario-personal", "--private", "-y"]);
    assert_eq!(e.last_mp(), "DELETE /api/brain/notes/diario-personal?scope=private");
    assert_eq!(e.run(&["brain", "rm", "sales/pricing", "-y"]).rc, 1);
    let o = e.run_with(&["brain", "write", "people/ana", "--append"], &[], Some("more"));
    assert_eq!(e.last()["body"]["append"], true);
    has(&o, "Appended to people/ana");
    e.run(&["brain", "write", "sales/team", "--org", "--file", note.to_str().unwrap()]);
    assert_eq!(e.last()["body"]["visibility"], "org");
    e.run(&["brain", "rm", "sales/team", "--org", "-y"]);
    assert_eq!(e.last_path(), "/api/brain/notes/sales/team?scope=org");

    // ── graph ──
    let o = e.run(&["brain", "graph"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_path(), "/api/brain/graph");
    has(&o, "Brain graph · 4 notes · 2 links · 3 folders");
    has(&o, "    processes/onboarding — Onboarding (2)");
    has(&o, "Orphans (no links in or out): 1");
    has(&o, "Folders: (root) (1), clients (1), people (1), processes (1)");
    has(&e.run_with(&["brain", "graph"], &[("HIVEFLOW_ORG_ID", "bare")], None), "Brain graph · 4 notes");
    let o = e.run(&["brain", "graph", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["nodes"].as_array().unwrap().len(), 4);

    // ── misc ──
    has(&e.run(&["brain"]), "hiveflow brain search <text>");
    has(&e.run(&["brain", "--help"]), "hiveflow brain graph");
    assert_eq!(e.run(&["brain", "frobnicate"]).rc, 1);
    let o = e.run_with(&["brain", "ls"], &[("HIVEFLOW_API_URL", "http://127.0.0.1:1")], None);
    has(&o, "Could not reach");
    let o = e.run_with(&["brain", "ls"], &[("HIVEFLOW_API_URL", &format!("{}/nothing", e.url))], None);
    has(&o, "does not have the Brain yet");
    let o = e.run_with(&["brain", "frobnicate"], &[("HIVEFLOW_LANG", "es")], None);
    has(&o, "Subcomando desconocido 'frobnicate'");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    assert_eq!(e.run(&["brain", "ls"]).rc, 1, "without session");
}
