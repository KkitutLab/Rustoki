use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const KTL_KEY: &str = "0KTL";
const KTL_VALUE: &str = "DO_NOT_TRANSLATE_THIS_KEY!";
const LANGS: [&str; 3] = ["en-US", "ko-KR", "zh-CN"];

fn load_lang(lang: &str) -> BTreeMap<String, String> {
    let path = Path::new("lang").join(format!("{lang}.json"));
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let value: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", path.display()));
    let block = value
        .get(lang)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| panic!("missing object \"{lang}\" in {}", path.display()));
    assert_eq!(
        block.get(KTL_KEY).and_then(|v| v.as_str()),
        Some(KTL_VALUE),
        "invalid {KTL_KEY} in {}",
        path.display()
    );
    block
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect()
}

fn generate_translations() {
    println!("cargo:rerun-if-changed=lang");
    for lang in LANGS {
        println!("cargo:rerun-if-changed=lang/{lang}.json");
    }

    let maps: Vec<(&str, BTreeMap<String, String>)> =
        LANGS.iter().map(|lang| (*lang, load_lang(lang))).collect();

    let keys: BTreeSet<&str> = maps[0].1.keys().map(String::as_str).collect();
    for (lang, map) in &maps[1..] {
        let other: BTreeSet<&str> = map.keys().map(String::as_str).collect();
        if keys != other {
            let missing: Vec<_> = keys.difference(&other).collect();
            let extra: Vec<_> = other.difference(&keys).collect();
            panic!(
                "translation keys for {lang} do not match en-US: missing={missing:?} extra={extra:?}"
            );
        }
    }

    let mut out = String::new();
    for (lang, map) in &maps {
        let lookup = match *lang {
            "en-US" => "lookup_en",
            "ko-KR" => "lookup_ko",
            "zh-CN" => "lookup_zh",
            _ => unreachable!(),
        };
        writeln!(
            out,
            "pub(super) fn {lookup}(key: &str) -> Option<&'static str> {{"
        )
        .unwrap();
        writeln!(out, "    match key {{").unwrap();
        for (key, value) in map {
            writeln!(out, "        {key:?} => Some({value:?}),").unwrap();
        }
        writeln!(out, "        _ => None,").unwrap();
        writeln!(out, "    }}").unwrap();
        writeln!(out, "}}").unwrap();
    }

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR not set");
    fs::write(PathBuf::from(out_dir).join("translations.rs"), out)
        .expect("failed to write translations.rs");
}

fn git(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn main() {
    generate_translations();

    // Re-run when the git state may have changed.
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/tags/");
    println!("cargo:rerun-if-changed=build.rs");

    // e.g. "1.0.0", "1.0.0-3-gf45f618", "f45f618-dirty" (no tag yet), or "unknown".
    let describe =
        git(&["describe", "--tags", "--always", "--dirty"]).unwrap_or_else(|| "unknown".into());
    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());

    println!("cargo:rustc-env=GIT_DESCRIBE={describe}");
    println!("cargo:rustc-env=GIT_COMMIT={commit}");
}
