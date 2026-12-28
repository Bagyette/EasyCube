//! Texts, one JSON file per language. Missing keys fall back to English.
use std::{collections::HashMap, sync::OnceLock};

macro_rules! langs {
    ($($code:literal $name:literal),*) => {
        const FILES: &[(&str, &str, &str)] = &[$(($code, $name, include_str!(concat!("../locales/", $code, ".json")))),*];
    };
}
langs!("en" "English", "de" "Deutsch", "es" "Español", "fr" "Français", "hi" "हिन्दी", "id" "Bahasa Indonesia",
    "it" "Italiano", "ja" "日本語", "ko" "한국어", "nl" "Nederlands", "pl" "Polski", "pt" "Português",
    "ru" "Русский", "tr" "Türkçe", "uk" "Українська", "vi" "Tiếng Việt", "zh" "中文");

type Table = HashMap<&'static str, HashMap<String, String>>;

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| FILES.iter().map(|(code, _, text)| (*code, serde_json::from_str(text).expect("locale file"))).collect())
}

pub fn tr(lang: &str, key: &str) -> &'static str {
    let table = table();
    table.get(lang).and_then(|t| t.get(key)).or_else(|| table["en"].get(key)).map_or("?", String::as_str)
}

pub fn languages() -> Vec<(&'static str, &'static str)> {
    FILES.iter().map(|(c, n, _)| (*c, *n)).collect()
}

pub fn system() -> String {
    let locale = sys_locale::get_locale().unwrap_or_default().to_lowercase();
    FILES.iter().map(|f| f.0).find(|c| locale.starts_with(c)).unwrap_or("en").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_language_is_complete() {
        for (code, _) in languages() {
            for key in table()["en"].keys() {
                assert!(table()[code].contains_key(key), "{code} misses {key}");
            }
        }
    }
}
