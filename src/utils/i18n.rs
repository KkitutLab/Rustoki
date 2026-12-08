mod generated {
    include!(concat!(env!("OUT_DIR"), "/translations.rs"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    EnUs,
    KoKr,
    ZhCn,
}

impl Lang {
    /// Maps a Discord locale string to a supported language.
    /// Unsupported locales fall back to English.
    pub fn from_locale(locale: &str) -> Self {
        match locale {
            "ko" | "ko-KR" => Self::KoKr,
            "zh-CN" => Self::ZhCn,
            _ => Self::EnUs,
        }
    }
}

/// Looks up a translation by key.
pub fn tr(lang: Lang, key: &str) -> &'static str {
    let found = match lang {
        Lang::EnUs => generated::lookup_en(key),
        Lang::KoKr => generated::lookup_ko(key).or_else(|| generated::lookup_en(key)),
        Lang::ZhCn => generated::lookup_zh(key).or_else(|| generated::lookup_en(key)),
    };
    found.unwrap_or_else(|| panic!("missing translation key: {key}"))
}

/// Looks up a translation and replaces positional placeholders (`{0}`, `{1}`, ...).
pub fn tr_args(lang: Lang, key: &str, args: &[&str]) -> String {
    let mut text = tr(lang, key).to_string();
    for (i, arg) in args.iter().enumerate() {
        text = text.replace(&format!("{{{i}}}"), arg);
    }
    text
}
