//! Runs cleanup rules and collects the exact files each one nominates.

use cleanzo_domain::*;
use cleanzo_platform::dir::{self, Entry};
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
    let mut w = RuleWalk {
        rule,
        policy,
        job,
        volume: 0,
        newest_allowed: now_filetime() - i64::from(days) * FILETIME_PER_DAY,
        items: vec![],
        protected: 0,
        inaccessible: 0,
    };
    let mut location = None;
    for pattern in &rule.paths {
        for root in expand(base, pattern) {
            let Ok(info) = fs::info(&root) else { continue };
            w.volume = info.volume;
            location.get_or_insert_with(|| root.clone());
            if rule.idle_groups {
                w.idle_groups(&root);
            } else {
                w.collect(&root);
            }
        }
    }
    (!w.items.is_empty()).then(|| FoundGroup {
        blocked: now.blocked(&rule.closed, rule.defer_during_install),
        location: location.unwrap_or_else(|| base.clone()),
        rule: rule.clone(),
        protected: w.protected,
        inaccessible: w.inaccessible,
        items: w.items,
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

struct RuleWalk<'a> {
    rule: &'a Rule,
    policy: &'a Policy,
    job: &'a JobToken,
    volume: u64,
    newest_allowed: i64,
    items: Vec<Candidate>,
    protected: u64,
    inaccessible: u64,
}

enum Verdict {
    Take,
    Ignore,
    TooNew,
    Protected,
}

impl RuleWalk<'_> {
    fn judge(&self, path: &Path, e: &Entry) -> Verdict {
        let Some(name) = e.name.to_str() else { return Verdict::Protected };
        if !self.rule.files.is_empty() && !self.rule.files.iter().any(|p| matches(p, name)) {
            return Verdict::Ignore;
        }
        // Copying keeps the old modified time but sets a new created time, so the newer one counts.
        if e.created.max(e.modified) > self.newest_allowed {
            return Verdict::TooNew;
        }
        if e.attributes & UNSAFE_ATTRIBUTES != 0 || e.file_id == 0 || self.policy.check(path, Purpose::Cache).is_err() {
            return Verdict::Protected;
        }
        Verdict::Take
    }

    fn candidate(&self, path: PathBuf, e: &Entry) -> Candidate {
        Candidate { path, identity: FileIdentity { volume: self.volume, file_id: e.file_id, size: e.size, modified: e.modified } }
    }

    fn collect(&mut self, root: &Path) {
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if self.job.cancelled() {
                return;
            }
            let Ok(entries) = dir::read(&dir) else {
                self.inaccessible += 1;
                continue;
            };
            for e in entries {
                let path = dir.join(&e.name);
                if e.is_dir() {
                    if e.is_reparse() || e.name.to_str().is_none_or(is_sensitive_name) {
                        self.protected += 1;
                    } else if self.rule.recursive {
                        stack.push(path);
                    }
                    continue;
                }
                match self.judge(&path, &e) {
                    Verdict::Take => {
                        self.job.add(1, e.size);
                        let c = self.candidate(path, &e);
                        self.items.push(c);
                    }
                    Verdict::Protected => self.protected += 1,
                    Verdict::Ignore | Verdict::TooNew => {}
                }
            }
        }
    }

    /// Treat each top-level item as one unit. One recent, protected or unreadable file inside
    /// keeps the whole unit, because a program may still be using it.
    fn idle_groups(&mut self, root: &Path) {
        let Ok(top) = dir::read(root) else {
            self.inaccessible += 1;
            return;
        };
        for e in top {
            if self.job.cancelled() {
                return;
            }
            let path = root.join(&e.name);
            if !e.is_dir() {
                match self.judge(&path, &e) {
                    Verdict::Take => {
                        self.job.add(1, e.size);
                        let c = self.candidate(path, &e);
                        self.items.push(c);
                    }
                    Verdict::Protected => self.protected += 1,
                    Verdict::Ignore | Verdict::TooNew => {}
                }
                continue;
            }
            if e.is_reparse() || self.policy.is_excluded(&path) {
                self.protected += 1;
                continue;
            }
            match self.whole_unit(path) {
                Ok(items) => {
                    self.job.add(items.len() as u64, items.iter().map(|i| i.identity.size).sum());
                    self.items.extend(items);
                }
                Err(Verdict::Protected) => self.protected += 1,
                Err(_) => {}
            }
        }
    }

    fn whole_unit(&self, top: PathBuf) -> Result<Vec<Candidate>, Verdict> {
        let mut items = vec![];
        let mut stack = vec![top];
        while let Some(dir) = stack.pop() {
            if self.job.cancelled() {
                return Err(Verdict::Ignore);
            }
            for e in dir::read(&dir).map_err(|_| Verdict::Protected)? {
                let path = dir.join(&e.name);
                if e.is_dir() {
                    if e.is_reparse() || e.name.to_str().is_none_or(is_sensitive_name) {
                        return Err(Verdict::Protected);
                    }
                    stack.push(path);
                    continue;
                }
                match self.judge(&path, &e) {
                    Verdict::Take => items.push(self.candidate(path, &e)),
                    Verdict::Ignore => {}
                    v => return Err(v),
                }
            }
        }
        Ok(items)
    }
}
