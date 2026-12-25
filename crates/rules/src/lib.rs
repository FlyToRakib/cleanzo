//! Declarative cleanup rules. A rule can only nominate files; it grants no authority.

use cleanzo_domain::Risk;
use cleanzo_platform::{folders::Folders, path::validate_component};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::PathBuf;

pub const SCHEMA_VERSION: u32 = 1;
const BUILTIN: &str = include_str!("../../../rules/builtin/catalog.json");

#[derive(Debug, thiserror::Error)]
#[error("invalid rule catalog: {0}")]
pub struct RuleError(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Base {
    Local,
    LocalLow,
    Roaming,
}

impl Base {
    pub fn resolve(self, f: &Folders) -> &PathBuf {
        match self {
            Self::Local => &f.local,
            Self::LocalLow => &f.local_low,
            Self::Roaming => &f.roaming,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub version: u32,
    pub title: String,
    pub owner: String,
    pub category: String,
    pub risk: Risk,
    pub why: String,
    pub impact: String,
    pub base: Base,
    /// Relative folders. A component may be `*` or end in `*`; it matches one level only.
    pub paths: Vec<String>,
    /// File name patterns with `*`. Empty means every file.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default = "yes")]
    pub recursive: bool,
    #[serde(default)]
    pub min_age_days: u32,
    /// Skip a whole top-level item when anything inside it is newer than the minimum age.
    #[serde(default)]
    pub idle_groups: bool,
    /// Lowercase program names that must not be running.
    #[serde(default)]
    pub closed: Vec<String>,
    /// Wait while an installer or a pending restart may still need these files.
    #[serde(default)]
    pub defer_during_install: bool,
    /// Where the claim that this is regenerable comes from.
    pub source: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Catalog {
    pub schema: u32,
    pub version: u32,
    pub rules: Vec<Rule>,
}

pub fn builtin() -> Result<Catalog, RuleError> {
    parse(BUILTIN)
}

pub fn parse(text: &str) -> Result<Catalog, RuleError> {
    if text.len() > 1 << 20 {
        return Err(RuleError("too large".into()));
    }
    let c: Catalog = serde_json::from_str(text).map_err(|e| RuleError(e.to_string()))?;
    if c.schema != SCHEMA_VERSION {
        return Err(RuleError(format!("unsupported schema {}", c.schema)));
    }
    let mut seen = HashSet::new();
    for r in &c.rules {
        let bad = |m: &str| Err(RuleError(format!("{}: {m}", r.id)));
        if r.id.is_empty() || !r.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') || !seen.insert(&r.id) {
            return bad("ID is malformed or repeated");
        }
        if r.risk == Risk::Advanced {
            return bad("rules may only be safe or recommended");
        }
        if r.paths.is_empty() || [&r.title, &r.owner, &r.why, &r.impact, &r.source].iter().any(|s| s.trim().is_empty()) {
            return bad("a required field is empty");
        }
        for p in &r.paths {
            let parts: Vec<_> = p.split('/').collect();
            if parts[0].contains('*') {
                return bad("the first folder must be exact");
            }
            for part in parts {
                let stem = part.strip_suffix('*').unwrap_or(part);
                if !stem.is_empty() && validate_component(stem.trim_end()).is_err() || part.is_empty() || stem.contains('*') {
                    return bad("unsafe folder pattern");
                }
            }
        }
        if r.files.iter().any(|f| f.is_empty() || f.contains(['/', '\\', ':'])) {
            return bad("unsafe file pattern");
        }
        if r.closed.iter().any(|n| !n.ends_with(".exe") || *n != n.to_lowercase()) {
            return bad("program names must be lowercase .exe names");
        }
        if r.paths.iter().any(|p| p.eq_ignore_ascii_case("temp")) && (r.min_age_days < 7 || !r.idle_groups) {
            return bad("temporary files need at least 7 idle days");
        }
    }
    Ok(c)
}

/// Case-insensitive `*` matching.
pub fn matches(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.to_lowercase(), name.to_lowercase());
    let mut parts = p.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = n.strip_prefix(first) else { return false };
    let mut parts: Vec<_> = parts.collect();
    let Some(last) = parts.pop() else { return rest.is_empty() };
    for part in parts {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleanzo_safety::{Policy, Purpose};
    use proptest::prelude::*;

    #[test]
    fn builtin_catalog_is_valid_and_every_rule_passes_the_policy() {
        let c = builtin().unwrap();
        assert!(c.rules.len() > 15);
        let p = |s: &str| PathBuf::from(s);
        let f = Folders {
            profile: p(r"C:\Users\me"),
            local: p(r"C:\Users\me\AppData\Local"),
            local_low: p(r"C:\Users\me\AppData\LocalLow"),
            roaming: p(r"C:\Users\me\AppData\Roaming"),
            personal: vec![p(r"C:\Users\me\Documents")],
            system: vec![p(r"C:\Windows")],
            profiles_root: p(r"C:\Users"),
            start_menus: vec![],
        };
        let policy = Policy::new(f.clone(), p(r"C:\Users\me\AppData\Local\Cleanzo"), vec![], None);
        for r in &c.rules {
            for path in &r.paths {
                let mut t = r.base.resolve(&f).clone();
                t.extend(path.replace('*', "x").split('/'));
                t.push(r.files.first().map_or("sample.bin".into(), |x| x.replace('*', "x")));
                assert_eq!(policy.check(&t, Purpose::Cache), Ok(()), "{}: {}", r.id, t.display());
            }
        }
    }

    #[test]
    fn hostile_rules_are_rejected() {
        let make = |paths: &str, extra: &str| {
            format!(
                r#"{{"schema":1,"version":1,"rules":[{{"id":"x","version":1,"title":"t","owner":"o","category":"c","risk":"safe",
                "why":"w","impact":"i","base":"local","paths":{paths},"source":"s"{extra}}}]}}"#
            )
        };
        assert!(parse(&make(r#"["App/Cache"]"#, "")).is_ok());
        for bad in [
            r#"["../x"]"#,
            r#"["*"]"#,
            r#"["C:/x"]"#,
            r#"["a/../b"]"#,
            r#"["a/b:s"]"#,
            r#"["a\\b"]"#,
            "[]",
            r#"["a//b"]"#,
            r#"["Temp"]"#,
            r#"["a/*b*"]"#,
        ] {
            assert!(parse(&make(bad, "")).is_err(), "{bad}");
        }
        assert!(parse(&make(r#"["App/Cache"]"#, r#","command":"del""#)).is_err());
        assert!(parse(&make(r#"["App/Cache"]"#, r#","files":["..\\x"]"#)).is_err());
    }

    #[test]
    fn wildcard_matching() {
        assert!(matches("thumbcache_*.db", "ThumbCache_96.db"));
        assert!(!matches("thumbcache_*.db", "thumbcache_96.db.bak"));
        assert!(matches("*", "x"));
        assert!(matches("a*b*c", "a1b2c"));
        assert!(!matches("abc", "abcd"));
    }

    proptest! {
        #[test]
        fn parser_never_panics(s in ".{0,300}") { let _ = parse(&s); }
        #[test]
        fn matcher_never_panics(p in "[a*é]{0,8}", n in "[aé.]{0,8}") { let _ = matches(&p, &n); }
    }
}
