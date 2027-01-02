//! Texte in zwei Sprachen. Beide stehen dort, wo sie gebraucht werden.
use std::sync::atomic::{AtomicBool, Ordering};

use crate::settings::Language;

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set(language: Language) {
    ENGLISH.store(language == Language::En, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn t(german: &'static str, english_: &'static str) -> &'static str {
    if english() { english_ } else { german }
}

/// Wie `format!`, mit je einem Muster für Deutsch und Englisch.
macro_rules! say {
    ($german:literal, $english:literal $(, $arg:expr)* $(,)?) => {
        if $crate::text::english() { format!($english $(, $arg)*) } else { format!($german $(, $arg)*) }
    };
}
pub(crate) use say;
