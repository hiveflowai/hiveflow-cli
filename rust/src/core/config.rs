//! Configuración persistente ~/.config/hiveflow/config.json (port de lib/core/config.sh).
//! Mismo archivo y formato que el CLI de bash: ambos conviven.
//!
//! Las rutas aceptan el subconjunto de jq que usa el CLI:
//! `.a.b`, `.a["clave con puntos"]`, `.lista[0]`.
use serde_json::{Map, Value};
use std::path::PathBuf;

/// `<home>/.config/hiveflow` en todas las plataformas (en Windows también: la app
/// de escritorio lo lee ahí). `dirs::home_dir()` = $HOME en unix y el perfil del
/// usuario (%USERPROFILE%) en Windows.
pub fn dir() -> PathBuf {
    match std::env::var("HF_CONFIG_DIR").or_else(|_| std::env::var("HIVEFLOW_CONFIG_DIR")) {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".config").join("hiveflow"),
    }
}

pub fn file() -> PathBuf {
    match std::env::var("HF_CONFIG_FILE") {
        Ok(f) if !f.is_empty() => PathBuf::from(f),
        _ => dir().join("config.json"),
    }
}

pub fn init() {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let f = file();
    if !f.exists() {
        let _ = std::fs::write(&f, "{}\n");
        set_private(&f);
    }
}

fn set_private(p: &std::path::Path) { crate::core::sys::set_mode(p, 0o600) }

pub fn load() -> Value {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| Value::Object(Map::new()))
}

pub fn save(v: &Value) -> anyhow::Result<()> {
    let f = file();
    if let Some(parent) = f.parent() { std::fs::create_dir_all(parent)?; }
    let tmp = f.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(v)? + "\n")?;
    set_private(&tmp);
    std::fs::rename(&tmp, &f)?;
    set_private(&f);
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Seg { Key(String), Idx(usize) }

/// Parsea una ruta estilo jq: `.a.b["c.d"][0]`.
pub fn parse_path(path: &str) -> Vec<Seg> {
    let mut segs = Vec::new();
    let b = path.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'.' => {
                i += 1;
                let start = i;
                while i < b.len() && b[i] != b'.' && b[i] != b'[' { i += 1; }
                if i > start { segs.push(Seg::Key(path[start..i].to_string())); }
            }
            b'[' => {
                i += 1;
                if i < b.len() && b[i] == b'"' {
                    i += 1;
                    let mut s = String::new();
                    while i < b.len() && b[i] != b'"' {
                        if b[i] == b'\\' && i + 1 < b.len() { i += 1; }
                        s.push(path[i..].chars().next().unwrap());
                        i += path[i..].chars().next().unwrap().len_utf8();
                    }
                    i += 1; // "
                    while i < b.len() && b[i] != b']' { i += 1; }
                    i += 1;
                    segs.push(Seg::Key(s));
                } else {
                    let start = i;
                    while i < b.len() && b[i] != b']' { i += 1; }
                    let n = path[start..i].trim().parse().unwrap_or(0);
                    i += 1;
                    segs.push(Seg::Idx(n));
                }
            }
            _ => {
                let start = i;
                while i < b.len() && b[i] != b'.' && b[i] != b'[' { i += 1; }
                segs.push(Seg::Key(path[start..i].to_string()));
            }
        }
    }
    segs
}

pub fn lookup<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for s in parse_path(path) {
        cur = match s {
            Seg::Key(k) => cur.get(&k)?,
            Seg::Idx(n) => cur.get(n)?,
        };
    }
    Some(cur)
}

/// Igual que `jq -r "<path> // empty"`: null y false → "".
pub fn value_to_str(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "true".into(),
        Value::Number(n) => n.to_string(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

pub fn get(path: &str) -> Option<Value> {
    let root = load();
    lookup(&root, path).cloned()
}

/// hf_config_get <path>
pub fn get_str(path: &str) -> String {
    get(path).map(|v| value_to_str(&v)).unwrap_or_default()
}

pub fn get_or(path: &str, default: &str) -> String {
    let v = get_str(path);
    if v.is_empty() { default.to_string() } else { v }
}

pub fn set_in(root: &mut Value, path: &str, val: Value) {
    let segs = parse_path(path);
    if segs.is_empty() { *root = val; return; }
    let mut cur = root;
    for s in &segs {
        cur = match s {
            Seg::Key(k) => {
                if !cur.is_object() { *cur = Value::Object(Map::new()); }
                cur.as_object_mut().unwrap().entry(k.clone()).or_insert(Value::Null)
            }
            Seg::Idx(n) => {
                if !cur.is_array() { *cur = Value::Array(vec![]); }
                let a = cur.as_array_mut().unwrap();
                while a.len() <= *n { a.push(Value::Null); }
                &mut a[*n]
            }
        };
    }
    *cur = val;
}

pub fn del_in(root: &mut Value, path: &str) {
    let mut segs = parse_path(path);
    let Some(last) = segs.pop() else { return };
    let mut cur = root;
    for s in &segs {
        let next = match s {
            Seg::Key(k) => cur.get_mut(k.as_str()),
            Seg::Idx(n) => cur.get_mut(*n),
        };
        match next { Some(n) => cur = n, None => return }
    }
    match last {
        Seg::Key(k) => { if let Some(o) = cur.as_object_mut() { o.shift_remove(&k); } }
        Seg::Idx(n) => { if let Some(a) = cur.as_array_mut() { if n < a.len() { a.remove(n); } } }
    }
}

/// hf_config_set <path> <string>
pub fn set(path: &str, val: &str) { set_value(path, Value::String(val.to_string())); }

pub fn set_value(path: &str, val: Value) {
    let mut root = load();
    set_in(&mut root, path, val);
    let _ = save(&root);
}

/// hf_config_del <path>
pub fn del(path: &str) {
    let mut root = load();
    del_in(&mut root, path);
    let _ = save(&root);
}

/// Modelo por defecto por proveedor (hf_default_model).
pub fn default_model(provider: &str) -> String {
    match provider {
        "claude" | "hiveflow" => std::env::var("HIVEFLOW_DEFAULT_CLAUDE_MODEL")
            .ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "claude-sonnet-4-6".into()),
        "chatgpt" => "gpt-4o".into(),
        "gemini" => "gemini-2.5-pro".into(),
        "ollama" => "qwen3:8b".into(),
        _ => String::new(),
    }
}

/// hf_hiveflow_model: vacío o el viejo claude-sonnet-5 → default.
pub fn hiveflow_model(m: &str) -> String {
    match m { "" | "claude-sonnet-5" => default_model("hiveflow"), o => o.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn paths() {
        assert_eq!(parse_path(".a.b"), vec![Seg::Key("a".into()), Seg::Key("b".into())]);
        assert_eq!(parse_path(".auth.tokens[\"localhost:3001\"]"), vec![Seg::Key("auth".into()), Seg::Key("tokens".into()), Seg::Key("localhost:3001".into())]);
        assert_eq!(parse_path(".x[2]"), vec![Seg::Key("x".into()), Seg::Idx(2)]);
    }
    #[test]
    fn set_get_del() {
        let mut v = json!({});
        set_in(&mut v, ".auth.tokens[\"a.b:1\"]", json!("t"));
        assert_eq!(lookup(&v, ".auth.tokens[\"a.b:1\"]"), Some(&json!("t")));
        del_in(&mut v, ".auth.tokens[\"a.b:1\"]");
        assert_eq!(v, json!({"auth":{"tokens":{}}}));
        assert_eq!(value_to_str(&json!(false)), "");
        assert_eq!(value_to_str(&json!(3)), "3");
    }
}

/// hf_active_tool / hf_active_mode (repl.sh), usados por varios módulos.
pub fn active_tool() -> String { get_str(".tool") }
/// Modo por defecto: `safe`. `auto` (sin avisos) solo si el usuario lo elige.
pub fn active_mode() -> String { get_or(".mode", "safe") }
