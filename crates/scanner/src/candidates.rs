//! Runs cleanup rules and collects the exact files each one nominates.

use cleanzo_domain::*;
use cleanzo_platform::dir::{self, Entry};
use cleanzo_platform::path::validate_component;
use cleanzo_platform::{fs, process, registry};
use cleanzo_rules::{Catalog, Rule, matches};
use cleanzo_safety::{Policy, Purpose, is_sensitive_name};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Attributes that put a file out of reach for automatic cleaning.
pub const UNSAFE_ATTRIBUTES: u32 =
    fs::ATTR_REPARSE | fs::ATTR_CLOUD | fs::ATTR_SYNC | fs::ATTR_SYSTEM | fs::ATTR_READONLY | fs::ATTR_ENCRYPTED;

#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub identity: FileIdentity,
}

pub struct FoundGroup {
    pub rule: Rule,
    pub location: PathBuf,
    pub items: Vec<Candidate>,
    pub blocked: Option<String>,
    pub protected: u64,
    pub inaccessible: u64,
}

/// Live evidence that decides whether a rule may act right now.
pub struct Conditions {
    running: Option<process::Running>,
    installing: bool,
}

impl Conditions {
    pub fn now(check_installers: bool) -> Self {
        Self {
            running: process::running(false),
            installing: check_installers && (process::installer_active() || registry::reboot_pending()),
        }
    }

    /// Why files owned by these programs must wait, if they must.
    pub fn blocked(&self, closed: &[String], defer_during_install: bool) -> Option<String> {
        if defer_during_install && self.installing {
            return Some("An installer is running or Windows needs a restart. Restart, then scan again.".into());
        }
        if closed.is_empty() {
            return None;
        }
        let Some(r) = &self.running else { return Some("Could not check which apps are open.".into()) };
        closed.iter().find(|c| r.names.contains(*c)).map(|c| format!("Close {} first, then scan again.", c.trim_end_matches(".exe")))
    }
}

pub fn scan(catalog: &Catalog, deep: bool, temp_age_days: u32, policy: &Policy, now: &Conditions, job: &JobToken) -> Vec<FoundGroup> {
    job.phase("Checking known cache locations", None);
    let mut found: Vec<_> = catalog
        .rules
        .par_iter()
        .filter(|r| deep || r.risk == Risk::Safe)
        .filter_map(|r| run_rule(r, temp_age_days, policy, now, job))
        .collect();
    found.sort_by_key(|g| std::cmp::Reverse(g.items.iter().map(|i| i.identity.size).sum::<u64>()));
    found
}

fn run_rule(rule: &Rule, temp_age_days: u32, policy: &Policy, now: &Conditions, job: &JobToken) -> Option<FoundGroup> {
    let days = if rule.idle_groups { rule.min_age_days.max(temp_age_days) } else { rule.min_age_days };
    let base = rule.base.resolve(policy.folders());
    let mut found = Found::default();
    let mut location = None;
    for root in rule.paths.iter().flat_map(|p| expand(base, p)) {
        let Ok(info) = fs::info(&root) else { continue };
        let w = RuleWalk { rule, policy, job, volume: info.volume, newest_allowed: now_filetime() - i64::from(days) * FILETIME_PER_DAY };
        found = found.merge(if rule.idle_groups { w.idle_groups(&root) } else { w.collect(&root) });
        location.get_or_insert(root);
    }
    (!found.items.is_empty()).then(|| FoundGroup {
        blocked: now.blocked(&rule.closed, rule.defer_during_install),
        location: location.unwrap_or_else(|| base.clone()),
        rule: rule.clone(),
        protected: found.protected,
        inaccessible: found.inaccessible,
        items: found.items,
    })
}

/// Turn a rule pattern into existing folders, refusing links at every level.
fn expand(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut at = vec![base.to_path_buf()];
    for part in pattern.split('/') {
        let mut next = vec![];
        for dir in at {
            if part.contains('*') {
                let list = dir::read(&dir).unwrap_or_default();
                next.extend(
                    list.iter()
                        .filter(|e| e.is_dir() && !e.is_reparse())
                        .filter(|e| e.name.to_str().is_some_and(|n| matches(part, n)))
                        .map(|e| dir.join(&e.name)),
                );
            } else {
                let p = dir.join(part);
                if fs::info(&p).is_ok_and(|i| i.is_dir() && !i.is_reparse()) {
                    next.push(p);
                }
            }
        }
        at = next;
    }
    at
}

#[derive(Default)]
struct Found {
    items: Vec<Candidate>,
    protected: u64,
    inaccessible: u64,
}

impl Found {
    fn merge(mut self, mut other: Self) -> Self {
        // Append to the longer list, so joining many parts stays cheap.
        if other.items.len() > self.items.len() {
            std::mem::swap(&mut self.items, &mut other.items);
        }
        self.items.append(&mut other.items);
        self.protected += other.protected;
        self.inaccessible += other.inaccessible;
        self
    }
}

struct RuleWalk<'a> {
    rule: &'a Rule,
    policy: &'a Policy,
    job: &'a JobToken,
    volume: u64,
    newest_allowed: i64,
}

enum Verdict {
    Take(Candidate),
    Ignore,
    TooNew,
    Protected,
}

impl RuleWalk<'_> {
    /// True when any ordinary file in this folder passes the policy, so each file only needs its
    /// own name checked. The full check runs again for every file before it is cleaned.
    fn folder_allowed(&self, dir: &Path) -> bool {
        self.policy.check(&dir.join("x"), Purpose::Cache).is_ok()
    }

    fn judge(&self, dir: &Path, folder_allowed: bool, e: &Entry) -> Verdict {
        let Some(name) = e.name.to_str() else { return Verdict::Protected };
        if !self.rule.files.is_empty() && !self.rule.files.iter().any(|p| matches(p, name)) {
            return Verdict::Ignore;
        }
        // Copying keeps the old modified time but sets a new created time, so the newer one counts.
        if e.created.max(e.modified) > self.newest_allowed {
            return Verdict::TooNew;
        }
        if e.attributes & UNSAFE_ATTRIBUTES != 0 || e.file_id == 0 {
            return Verdict::Protected;
        }
        let path = dir.join(name);
        let allowed = if folder_allowed {
            validate_component(name).is_ok() && !is_sensitive_name(name)
        } else {
            self.policy.check(&path, Purpose::Cache).is_ok()
        };
        if !allowed {
            return Verdict::Protected;
        }
        let identity = FileIdentity { volume: self.volume, file_id: e.file_id, size: e.size, modified: e.modified };
        Verdict::Take(Candidate { path, identity })
    }

    fn collect(&self, dir: &Path) -> Found {
        let mut found = Found::default();
        if self.job.cancelled() {
            return found;
        }
        let Ok(entries) = dir::read(dir) else {
            found.inaccessible = 1;
            return found;
        };
        let allowed = self.folder_allowed(dir);
        let mut dirs = vec![];
        for e in entries {
            if e.is_dir() {
                if e.is_reparse() || e.name.to_str().is_none_or(is_sensitive_name) {
                    found.protected += 1;
                } else if self.rule.recursive {
                    dirs.push(dir.join(&e.name));
                }
                continue;
            }
            match self.judge(dir, allowed, &e) {
                Verdict::Take(c) => found.items.push(c),
                Verdict::Protected => found.protected += 1,
                Verdict::Ignore | Verdict::TooNew => {}
            }
        }
        self.count(&found.items);
        dirs.par_iter().map(|d| self.collect(d)).reduce(Found::default, Found::merge).merge(found)
    }

    fn count(&self, items: &[Candidate]) {
        self.job.add(items.len() as u64, items.iter().map(|i| i.identity.size).sum());
    }

    /// Treat each top-level item as one unit. One recent, protected or unreadable file inside
    /// keeps the whole unit, because a program may still be using it.
    fn idle_groups(&self, root: &Path) -> Found {
        let Ok(top) = dir::read(root) else { return Found { inaccessible: 1, ..Default::default() } };
        let allowed = self.folder_allowed(root);
        top.par_iter()
            .map(|e| {
                let path = root.join(&e.name);
                let unit = if self.job.cancelled() {
                    Ok(vec![])
                } else if !e.is_dir() {
                    match self.judge(root, allowed, e) {
                        Verdict::Take(c) => Ok(vec![c]),
                        v => Err(v),
                    }
                } else if e.is_reparse() || e.name.to_str().is_none_or(is_sensitive_name) || self.policy.is_excluded(&path) {
                    Err(Verdict::Protected)
                } else {
                    self.whole_unit(path)
                };
                match unit {
                    Ok(items) => {
                        self.count(&items);
                        Found { items, ..Default::default() }
                    }
                    Err(Verdict::Protected) => Found { protected: 1, ..Default::default() },
                    Err(_) => Found::default(),
                }
            })
            .reduce(Found::default, Found::merge)
    }

    fn whole_unit(&self, top: PathBuf) -> Result<Vec<Candidate>, Verdict> {
        let mut items = vec![];
        let mut stack = vec![top];
        while let Some(dir) = stack.pop() {
            if self.job.cancelled() {
                return Err(Verdict::Ignore);
            }
            let allowed = self.folder_allowed(&dir);
            for e in dir::read(&dir).map_err(|_| Verdict::Protected)? {
                if e.is_dir() {
                    if e.is_reparse() || e.name.to_str().is_none_or(is_sensitive_name) {
                        return Err(Verdict::Protected);
                    }
                    stack.push(dir.join(&e.name));
                    continue;
                }
                match self.judge(&dir, allowed, &e) {
                    Verdict::Take(c) => items.push(c),
                    Verdict::Ignore => {}
                    v => return Err(v),
                }
            }
        }
        Ok(items)
    }
}
