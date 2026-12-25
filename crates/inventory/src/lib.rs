//! Installed-app inventory and leftover evidence. Read-only.
//!
//! Matching is deliberately broad on the "still installed" side: any hint that an app exists
//! hides its folder. Matching is strict on the "leftover" side.

use cleanzo_domain::*;
use cleanzo_platform::{dir, fs, packages, path::is_within, process, registry, tree};
use cleanzo_rules::Base;
use cleanzo_safety::{Policy, Purpose, is_sensitive_name, is_shared_folder};
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const IDLE_DAYS: i64 = 30;
const UNKNOWN_MIN_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone)]
pub struct App {
    pub key: String,
    pub name: String,
    pub publisher: String,
}

#[derive(Debug, Default)]
pub struct Inventory {
    pub apps: Vec<App>,
    /// False when any source could not be read. Leftovers are then never actionable.
    pub complete: bool,
    /// Normalised text of everything that hints at an existing app.
    hints: Vec<String>,
    install_paths: Vec<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    name: String,
    publisher: String,
    names: Vec<String>,
    folders: Vec<(Base, String)>,
}

fn known_apps() -> Vec<Known> {
    serde_json::from_str(include_str!("../../../rules/builtin/leftovers.json")).unwrap_or_default()
}

/// Letters and digits only, lowercase, so `VLC media player (64-bit)` and `vlc` can be compared.
pub fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl Inventory {
    pub fn collect(policy: &Policy) -> Self {
        let (entries, mut complete) = registry::uninstall_entries();
        let mut inv = Self::default();
        for e in entries {
            inv.hints.extend([&e.name, &e.publisher, &e.key, &e.install_location, &e.display_icon].map(|s| normalize(s)));
            if !e.install_location.is_empty() {
                inv.install_paths.push(e.install_location.into());
            }
            if !e.name.is_empty() {
                inv.apps.push(App { key: normalize(&e.name), name: e.name, publisher: e.publisher });
            }
        }
        match packages::current_user() {
            Some(list) => {
                for (name, publisher) in list {
                    inv.hints.extend([normalize(&name), normalize(&publisher)]);
                }
            }
            None => complete = false,
        }
        match process::running(true) {
            Some(r) => {
                inv.hints.extend(r.names.iter().map(|n| normalize(n.trim_end_matches(".exe"))));
                inv.install_paths.extend(r.paths);
            }
            None => complete = false,
        }
        for menu in &policy.folders().start_menus {
            shortcut_names(menu, &mut inv.hints);
        }
        inv.hints.retain(|h| h.len() >= 3);
        inv.complete = complete;
        inv
    }

    pub fn observations(&self) -> Vec<(String, String, String)> {
        self.apps.iter().map(|a| (a.key.clone(), a.name.clone(), a.publisher.clone())).collect()
    }

    /// Any sign that an app with this name exists.
    fn hinted(&self, name: &str) -> bool {
        let n = normalize(name);
        n.len() < 3 || self.hints.iter().any(|h| h.contains(&n) || (h.len() >= 4 && n.contains(h.as_str())))
    }

    fn in_use(&self, folder: &Path) -> bool {
        self.install_paths.iter().any(|p| is_within(p, folder))
    }
}

fn shortcut_names(root: &Path, out: &mut Vec<String>) {
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        for e in dir::read(&d).unwrap_or_default() {
            let name = e.name.to_string_lossy();
            if e.is_dir() && !e.is_reparse() && depth < 4 {
                stack.push((d.join(&e.name), depth + 1));
            } else if let Some(stem) = name.strip_suffix(".lnk") {
                out.push(normalize(stem));
            }
        }
    }
}

pub struct Leftover {
    pub app: String,
    pub publisher: String,
    pub path: PathBuf,
    pub identity: FileIdentity,
    pub facts: tree::TreeFacts,
    pub confidence: Confidence,
    pub evidence: Vec<String>,
    /// Set when the folder is shown for information only.
    pub blocked: Option<String>,
}

/// `observed` holds every app Cleanzo has ever seen installed on this PC, as (key, name, publisher).
pub fn leftovers(inv: &Inventory, observed: &[(String, String, String)], policy: &Policy, job: &JobToken) -> Vec<Leftover> {
    job.phase("Comparing app folders with installed apps", None);
    let f = policy.folders().clone();
    let known = known_apps();
    let installed: HashSet<&str> = inv.apps.iter().map(|a| a.key.as_str()).collect();
    let mut out: Vec<Leftover> = vec![];

    for k in &known {
        if inv.hinted(&k.name) || k.names.iter().any(|n| inv.hinted(n)) {
            continue;
        }
        for (base, rel) in &k.folders {
            let mut p = base.resolve(&f).clone();
            p.extend(rel.split('/'));
            let was_seen = observed.iter().any(|(key, ..)| k.names.iter().any(|n| key.contains(&normalize(n))));
            let (confidence, history) = if was_seen {
                (Confidence::High, "Cleanzo saw this app installed earlier")
            } else {
                (Confidence::Medium, "Cleanzo has no record of when it was removed")
            };
            let evidence = vec![format!("{} is known to use this folder", k.name), history.to_owned()];
            out.extend(inspect(inv, policy, p, &k.name, &k.publisher, confidence, evidence));
        }
    }

    let mut folders = vec![];
    for base in [&f.local, &f.roaming, &f.local_low] {
        for e in dir::read(base).unwrap_or_default() {
            let Some(name) = e.name.to_str() else { continue };
            let path = base.join(name);
            let skip = !e.is_dir() || e.is_reparse() || is_shared_folder(name) || inv.hinted(name);
            if !skip && !out.iter().any(|l| is_within(&l.path, &path)) {
                folders.push((name.to_owned(), path));
            }
        }
    }
    let found: Vec<_> = folders
        .into_par_iter()
        .filter(|_| !job.cancelled())
        .filter_map(|(name, path)| {
            let key = normalize(&name);
            let seen = observed.iter().find(|(k, ..)| *k == key && !installed.contains(k.as_str()));
            let l = if let Some((_, app, publisher)) = seen {
                let evidence = vec!["Cleanzo saw this app installed earlier".into(), "The folder has exactly the app's name".into()];
                inspect(inv, policy, path, app, publisher, Confidence::High, evidence)?
            } else {
                let evidence = vec!["No installed app matches this name".into()];
                let mut l = inspect(inv, policy, path, &name, "", Confidence::Low, evidence)?;
                if l.facts.bytes < UNKNOWN_MIN_BYTES {
                    return None;
                }
                l.blocked = Some("Not enough evidence to know which app owns this folder.".into());
                l
            };
            job.add(1, l.facts.bytes);
            Some(l)
        })
        .collect();
    out.extend(found);
    out.sort_by_key(|l| (l.blocked.is_some(), std::cmp::Reverse(l.facts.bytes)));
    out
}

fn inspect(
    inv: &Inventory,
    policy: &Policy,
    path: PathBuf,
    app: &str,
    publisher: &str,
    confidence: Confidence,
    mut evidence: Vec<String>,
) -> Option<Leftover> {
    let info = fs::info(&path).ok()?;
    if !info.is_dir() || info.is_reparse() || inv.in_use(&path) {
        return None;
    }
    let measured = tree::measure(&path, &is_sensitive_name);
    let facts = measured.as_ref().copied().unwrap_or_default();
    let idle_since = now_filetime() - IDLE_DAYS * FILETIME_PER_DAY;
    let blocked = if let Err(d) = policy.check(&path, Purpose::Leftover) {
        Some(format!("Protected: {}.", d.0))
    } else if measured.is_err() {
        Some("Some of this folder could not be read.".into())
    } else if !inv.complete {
        Some("Windows did not give a complete list of installed apps.".into())
    } else if facts.has_links || facts.has_cloud {
        Some("Contains links or cloud files.".into())
    } else if facts.has_sensitive {
        Some("May hold accounts, keys or saved work.".into())
    } else if facts.has_programs {
        Some("Contains programs, so it may be a portable app.".into())
    } else if facts.newest > idle_since {
        Some(format!("Something here changed in the last {IDLE_DAYS} days."))
    } else {
        None
    };
    evidence.push("Not found in installed apps, Store apps, Start menu or running programs".into());
    Some(Leftover {
        app: app.into(),
        publisher: publisher.into(),
        identity: FileIdentity { volume: info.volume, file_id: info.file_id, size: 0, modified: info.modified },
        path,
        facts,
        confidence,
        evidence,
        blocked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_app_list_parses_and_names_are_long_enough() {
        let k = known_apps();
        assert!(k.len() >= 15);
        for a in k {
            assert!(!a.publisher.is_empty() && !a.folders.is_empty());
            assert!(a.names.iter().all(|n| normalize(n).len() >= 3), "{}", a.name);
        }
    }

    #[test]
    fn any_hint_hides_a_folder() {
        let inv = Inventory { hints: vec![normalize("VLC media player"), normalize("Contoso Ltd")], ..Default::default() };
        assert!(inv.hinted("vlc"));
        assert!(inv.hinted("Contoso Ltd Tools"));
        assert!(inv.hinted("ab"), "very short names prove nothing");
        assert!(!inv.hinted("Audacity"));
    }
}
