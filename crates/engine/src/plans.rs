//! Turns a selection of opaque IDs into a sealed list of exact targets.

use crate::sessions::{Session, group_index};
use crate::{new_id, refused};
use cleanzo_cleanup::Target;
use cleanzo_domain::*;
use cleanzo_safety::{POLICY_VERSION, Policy, Purpose};
use cleanzo_scanner::candidates::Conditions;
use std::collections::HashSet;
use std::sync::Arc;

const LIFETIME_MS: i64 = 15 * 60_000;
const MAX_ITEMS: usize = 2_000_000;
const SHOWN_PATHS: usize = 200;

pub struct Plan {
    pub preview: PlanPreview,
    pub targets: Vec<Target>,
    pub kind: ScanKind,
    /// Per group: programs that must be closed, and whether installers block it.
    pub conditions: Vec<(Vec<String>, bool)>,
}

impl Plan {
    pub fn build(session: &Session, req: &PlanRequest, policy: &Policy, now: &Conditions) -> Result<Self> {
        let mut targets: Vec<Target> = vec![];
        let mut groups = vec![];
        let mut conditions = vec![];
        let mut seen = HashSet::new();
        let kind = match session {
            Session::Clean { summary, .. } => summary.kind,
            Session::Leftovers { .. } => ScanKind::Leftovers,
            Session::Analysis { .. } => ScanKind::Analysis,
            Session::Duplicates { .. } => ScanKind::Duplicates,
        };
        let allowed = match kind {
            ScanKind::Smart | ScanKind::Deep => matches!(req.action, Action::DeletePermanently | Action::Quarantine),
            ScanKind::Leftovers => req.action == Action::Quarantine,
            ScanKind::Analysis | ScanKind::Duplicates => req.action == Action::RecycleBin,
        };
        if !allowed {
            return refused("That action is not available for these items.");
        }
        for sel in &req.selections {
            if !seen.insert(&sel.group_id) {
                return refused("The same group was selected twice.");
            }
            let group = conditions.len();
            let first = targets.len();
            let only: Option<HashSet<u32>> = sel.only.as_ref().map(|v| v.iter().copied().collect());
            let except: HashSet<u32> = sel.except.iter().copied().collect();
            let wanted = |i: usize| only.as_ref().is_none_or(|o| o.contains(&(i as u32))) && !except.contains(&(i as u32));
            let target = |path, identity, purpose, reason: &str| Target {
                path,
                identity,
                purpose,
                reason: Arc::from(reason),
                group,
                tree: None,
                keeper: None,
                tidy_below: None,
            };
            let title = match session {
                Session::Clean { groups, .. } => {
                    let g = &groups[group_index(&sel.group_id, 'g', groups.len())?];
                    if let Some(why) = now.blocked(&g.rule.closed, g.rule.defer_during_install) {
                        return refused(format!("{}: {why}", g.rule.title));
                    }
                    let reason: Arc<str> = Arc::from(g.rule.title.as_str());
                    let tidy_below = g.rule.idle_groups.then(|| Arc::from(g.location.as_path()));
                    targets.extend(g.items.iter().enumerate().filter(|(i, _)| wanted(*i)).map(|(_, c)| Target {
                        reason: reason.clone(),
                        tidy_below: tidy_below.clone(),
                        ..target(c.path.clone(), c.identity, Purpose::Cache, "")
                    }));
                    conditions.push((g.rule.closed.clone(), g.rule.defer_during_install));
                    g.rule.title.clone()
                }
                Session::Leftovers { items, .. } => {
                    let l = &items[group_index(&sel.group_id, 'l', items.len())?];
                    if let Some(why) = &l.blocked {
                        return refused(format!("{}: {why}", l.app));
                    }
                    let mut t = target(l.path.clone(), l.identity, Purpose::Leftover, &format!("Leftover from {}", l.app));
                    t.tree = Some(l.facts);
                    targets.push(t);
                    conditions.push((vec![], true));
                    l.app.clone()
                }
                Session::Analysis { data, .. } => {
                    let Some(only) = &only else { return refused("Choose files one by one.") };
                    if sel.group_id != "files" || only.iter().any(|i| *i as usize >= data.files.len()) {
                        return refused("Unknown file.");
                    }
                    targets.extend(only.iter().map(|i| {
                        let f = &data.files[*i as usize];
                        target(data.file_path(f), f.identity, Purpose::Manual, "Picked by you")
                    }));
                    conditions.push((vec![], false));
                    "Large files".into()
                }
                Session::Duplicates { groups, .. } => {
                    let g = &groups[group_index(&sel.group_id, 'd', groups.len())?];
                    let Some(only) = &only else { return refused("Choose copies one by one.") };
                    if only.iter().any(|i| *i as usize >= g.members.len()) {
                        return refused("Unknown file.");
                    }
                    // The first copy that stays is the one every removal is compared with.
                    let Some(keep) = (0..g.members.len()).find(|i| !wanted(*i)) else {
                        return refused("Keep at least one copy in every group.");
                    };
                    let keep = &g.members[keep];
                    for (_, m) in g.members.iter().enumerate().filter(|(i, _)| wanted(*i)) {
                        let mut t = target(m.path.clone(), m.identity, Purpose::Manual, "Duplicate");
                        t.keeper = Some((keep.path.clone(), keep.identity));
                        targets.push(t);
                    }
                    conditions.push((vec![], false));
                    "Duplicate files".into()
                }
            };
            groups.push(PlanGroup {
                title,
                item_count: (targets.len() - first) as u64,
                bytes: targets[first..].iter().map(|t| t.tree.map_or(t.identity.size, |f| f.bytes)).sum(),
            });
        }
        let before = targets.len();
        targets.retain(|t| policy.check(&t.path, t.purpose).is_ok());
        if targets.is_empty() {
            return refused("Nothing here can be cleaned. Everything selected is protected or excluded.");
        }
        if targets.len() > MAX_ITEMS {
            return refused("Too many items for one plan. Select fewer groups.");
        }
        let preview = PlanPreview {
            plan_id: new_id(),
            digest: seal(&targets, req.action),
            action: req.action,
            item_count: targets.len() as u64,
            bytes: targets.iter().map(|t| t.tree.map_or(t.identity.size, |f| f.bytes)).sum(),
            rejected_count: (before - targets.len()) as u64,
            expires_ms: now_ms() + LIFETIME_MS,
            groups,
            paths: targets
                .iter()
                .filter(|t| t.purpose == Purpose::Manual)
                .take(SHOWN_PATHS)
                .map(|t| t.path.to_string_lossy().into_owned())
                .collect(),
        };
        Ok(Self { preview, targets, kind, conditions })
    }
}

fn seal(targets: &[Target], action: Action) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&POLICY_VERSION.to_le_bytes()).update(&[action as u8]);
    for t in targets {
        h.update(t.path.as_os_str().as_encoded_bytes()).update(&[0]);
        h.update(&t.identity.volume.to_le_bytes()).update(&t.identity.file_id.to_le_bytes());
        h.update(&t.identity.size.to_le_bytes()).update(&t.identity.modified.to_le_bytes());
    }
    h.finalize().to_hex().to_string()
}
