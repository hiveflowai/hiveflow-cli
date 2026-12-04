//! i18n: inglés por defecto, español opt-in (port de lib/core/i18n.sh).
//! Idioma: HIVEFLOW_LANG (env) > config `.lang` > "en".
use std::sync::atomic::{AtomicBool, Ordering};

static ES: AtomicBool = AtomicBool::new(false);

pub fn init() {
    let mut lang = std::env::var("HIVEFLOW_LANG").unwrap_or_default();
    if lang.is_empty() {
        lang = crate::core::config::get_str(".lang");
    }
    set(&lang);
}

pub fn set(lang: &str) {
    let es = lang == "es" || lang == "ES" || lang.starts_with("es_") || lang.starts_with("es-");
    ES.store(es, Ordering::Relaxed);
}

pub fn is_es() -> bool {
    ES.load(Ordering::Relaxed)
}

pub fn lang() -> &'static str {
    if is_es() { "es" } else { "en" }
}

/// hf_t <english> [<español>]: sin variante en español cae al inglés.
pub fn t(en: &str, es: &str) -> String {
    if is_es() && !es.is_empty() { es.to_string() } else { en.to_string() }
}

/// Atajo: `tr!("en", "es")` y con formato `tr!("en {}", "es {}"; x)`.
#[macro_export]
macro_rules! tr {
    ($en:expr, $es:expr) => { $crate::core::i18n::t(&$en, &$es) };
    ($en:literal, $es:literal; $($arg:expr),+ $(,)?) => {
        if $crate::core::i18n::is_es() { format!($es, $($arg),+) } else { format!($en, $($arg),+) }
    };
}
