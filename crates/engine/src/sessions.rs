//! Results of the latest scan of each kind, held in memory only. The UI sees pages and IDs.

use crate::{new_id, refused};
use cleanzo_domain::*;
use cleanzo_duplicates::Group;
use cleanzo_inventory::Leftover;
use cleanzo_platform::fs;
use cleanzo_safety::{Policy, Purpose};
use cleanzo_scanner::analysis::{Analysis, Folder};
use cleanzo_scanner::candidates::FoundGroup;
use std::path::PathBuf;
use std::time::Instant;

pub enum Session {
    Clean { summary: ScanSummary, groups: Vec<FoundGroup> },
    Leftovers { summary: ScanSummary, items: Vec<Leftover> },
    Analysis { id: String, data: Analysis, elapsed_ms: u64 },
    Duplicates { id: String, groups: Vec<Group>, cancelled: bool },
}

pub fn kind_name(k: ScanKind) -> &'static str {
    match k {
        ScanKind::Smart => "smart",
        ScanKind::Deep => "deep",
        ScanKind::Leftovers => "leftovers",
        ScanKind::Analysis => "analysis",
        ScanKind::Duplicates => "duplicates",
    }
}

/// Parse `<prefix><index>`, the only group ID format there is.
pub fn group_index(id: &str, prefix: char, len: usize) -> Result<usize> {
    let i = id.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok()).filter(|i| *i < len);
    i.ok_or_else(|| AppError::NotFound("this group".into()))
}

fn wrong<T>() -> Result<T> {
    refused("That does not belong to this kind of scan.")
}

impl Session {
    pub fn clean(kind: ScanKind, groups: Vec<FoundGroup>, job: &JobToken, started: Instant) -> Self {
        let view = groups.iter().enumerate().map(|(i, g)| CandidateGroup {
            id: format!("g{i}"),
            title: g.rule.title.clone(),
            owner: g.rule.owner.clone(),
            category: g.rule.category.clone(),
            risk: g.rule.risk,
            why: g.rule.why.clone(),
            impact: g.rule.impact.clone(),
            location: g.location.to_string_lossy().into_owned(),
            item_count: g.items.len() as u64,
            bytes: g.items.iter().map(|i| i.identity.size).sum(),
            // Only verified safe groups start selected. Everything else is the user's choice.
            preselected: g.rule.risk == Risk::Safe && g.blocked.is_none(),
            blocked_reason: g.blocked.clone(),
            confidence: None,
            evidence: vec![],
        });
        let summary = ScanSummary {
            scan_id: new_id(),
            kind,
            finished_ms: now_ms(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            groups: view.collect(),
            protected_count: groups.iter().map(|g| g.protected).sum(),
            inaccessible_count: groups.iter().map(|g| g.inaccessible).sum(),
            cancelled: job.cancelled(),
        };
        Self::Clean { summary, groups }
    }

    pub fn leftovers(items: Vec<Leftover>, job: &JobToken, started: Instant) -> Self {
        let groups = items.iter().enumerate().map(|(i, l)| CandidateGroup {
            id: format!("l{i}"),
            title: l.app.clone(),
            owner: l.publisher.clone(),
            category: "App leftovers".into(),
            risk: Risk::Advanced,
            why: "The app looks uninstalled, but this folder is still here.".into(),
            impact: "You lose the app's old settings if you install it again. You can restore the folder from quarantine.".into(),
            location: l.path.to_string_lossy().into_owned(),
            item_count: l.facts.files,
            bytes: l.facts.bytes,
            preselected: false,
            blocked_reason: l.blocked.clone(),
            confidence: Some(l.confidence),
            evidence: l.evidence.clone(),
        });
        let summary = ScanSummary {
            scan_id: new_id(),
            kind: ScanKind::Leftovers,
            finished_ms: now_ms(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            groups: groups.collect(),
            protected_count: 0,
            inaccessible_count: 0,
            cancelled: job.cancelled(),
        };
        Self::Leftovers { summary, items }
    }

    pub fn analysis(data: Analysis, started: Instant) -> Self {
        Self::Analysis { id: new_id(), data, elapsed_ms: started.elapsed().as_millis() as u64 }
    }

    pub fn duplicates(groups: Vec<Group>, job: &JobToken) -> Self {
        Self::Duplicates { id: new_id(), groups, cancelled: job.cancelled() }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Clean { summary, .. } | Self::Leftovers { summary, .. } => &summary.scan_id,
            Self::Analysis { id, .. } | Self::Duplicates { id, .. } => id,
        }
    }

    pub fn summary(&self) -> Option<&ScanSummary> {
        match self {
            Self::Clean { summary, .. } | Self::Leftovers { summary, .. } => Some(summary),
            _ => None,
        }
    }

    pub fn items(&self, group: &str, offset: usize, limit: usize) -> Result<CandidatePage> {
        let Self::Clean { groups, .. } = self else { return wrong() };
        let g = &groups[group_index(group, 'g', groups.len())?];
        let items = g.items.iter().enumerate().skip(offset).take(limit).map(|(i, c)| CandidateItem {
            id: i as u32,
            path: c.path.to_string_lossy().into_owned(),
            bytes: c.identity.size,
            modified_ms: filetime_to_ms(c.identity.modified),
        });
        Ok(CandidatePage { total: g.items.len() as u64, items: items.collect() })
    }

    pub fn path_of(&self, group: &str, item: u32) -> Result<PathBuf> {
        let i = item as usize;
        let missing = || AppError::NotFound("this item".into());
        match self {
            Self::Clean { groups, .. } => {
                let g = &groups[group_index(group, 'g', groups.len())?];
                g.items.get(i).map(|c| c.path.clone()).ok_or_else(missing)
            }
            Self::Leftovers { items, .. } => Ok(items[group_index(group, 'l', items.len())?].path.clone()),
            Self::Analysis { data, .. } if group == "folders" => {
                if i < data.folders.len() {
                    Ok(data.folder_path(item))
                } else {
                    Err(missing())
                }
            }
            Self::Analysis { data, .. } => data.files.get(i).map(|f| data.file_path(f)).ok_or_else(missing),
            Self::Duplicates { groups, .. } => {
                let g = &groups[group_index(group, 'd', groups.len())?];
                g.members.get(i).map(|m| m.path.clone()).ok_or_else(missing)
            }
        }
    }

    pub fn analysis_summary(&self) -> Result<AnalysisSummary> {
        let Self::Analysis { id, data, elapsed_ms } = self else { return wrong() };
        let root = &data.folders[0];
        Ok(AnalysisSummary {
            scan_id: id.clone(),
            root: data.root.to_string_lossy().into_owned(),
            bytes: root.bytes,
            allocated: root.allocated,
            files: root.files,
            folders: root.folders,
            inaccessible: data.inaccessible,
            links_skipped: data.links_skipped,
            cloud_only: data.cloud_only,
            hard_link_bytes: data.hard_link_bytes,
            elapsed_ms: *elapsed_ms,
            cancelled: data.cancelled,
            types: data.types.clone(),
        })
    }

    pub fn folder(&self, folder: u32) -> Result<FolderView> {
        const MAX_CHILDREN: usize = 500;
        let Self::Analysis { id, data, .. } = self else { return wrong() };
        let f = data.folders.get(folder as usize).ok_or_else(|| AppError::NotFound("this folder".into()))?;
        let node = |i: u32| {
            let f: &Folder = &data.folders[i as usize];
            FolderNode {
                id: i,
                name: f.name.to_string_lossy().into_owned(),
                bytes: f.bytes,
                allocated: f.allocated,
                files: f.files,
                folders: f.folders,
                has_children: !f.children.is_empty(),
            }
        };
        let mut order = f.children.clone();
        order.sort_unstable_by_key(|c| std::cmp::Reverse(data.folders[*c as usize].bytes));
        let mut breadcrumbs = vec![];
        let mut at = folder;
        while at != 0 {
            at = data.folders[at as usize].parent;
            breadcrumbs.insert(0, node(at));
        }
        Ok(FolderView {
            scan_id: id.clone(),
            node: node(folder),
            path: data.folder_path(folder).to_string_lossy().into_owned(),
            breadcrumbs,
            children: order.into_iter().take(MAX_CHILDREN).map(node).collect(),
            own_file_bytes: f.own_bytes,
            own_file_count: f.own_files,
        })
    }

    pub fn large_files(&self, q: &LargeFileQuery, policy: &Policy) -> Result<LargeFilePage> {
        let Self::Analysis { data, .. } = self else { return wrong() };
        let search = q.search.trim().to_lowercase();
        let newest = now_filetime() - i64::from(q.older_than_days) * FILETIME_PER_DAY;
        let mut hits: Vec<u32> = data
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                f.identity.size >= q.min_bytes
                    && (q.older_than_days == 0 || f.identity.modified <= newest)
                    && (q.extensions.is_empty() || {
                        let name = f.name.to_string_lossy().to_lowercase();
                        name.rsplit_once('.').is_some_and(|(_, e)| q.extensions.iter().any(|x| x == e))
                    })
                    && (search.is_empty() || f.name.to_string_lossy().to_lowercase().contains(&search))
            })
            .map(|(i, _)| i as u32)
            .collect();
        match q.sort {
            SortKey::Size => {} // already largest first
            SortKey::Name => hits.sort_by_cached_key(|i| data.files[*i as usize].name.to_string_lossy().to_lowercase()),
            SortKey::Modified => hits.sort_unstable_by_key(|i| data.files[*i as usize].identity.modified),
        }
        let items = hits.iter().skip(q.offset as usize).take(q.limit.min(500) as usize).map(|i| {
            let f = &data.files[*i as usize];
            LargeFile {
                id: *i,
                name: f.name.to_string_lossy().into_owned(),
                folder: data.folder_path(f.folder).to_string_lossy().into_owned(),
                bytes: f.identity.size,
                modified_ms: filetime_to_ms(f.identity.modified),
                protected_reason: protected(policy, &data.file_path(f), f.attributes),
            }
        });
        Ok(LargeFilePage {
            total: hits.len() as u64,
            bytes: hits.iter().map(|i| data.files[*i as usize].identity.size).sum(),
            items: items.collect(),
        })
    }

    pub fn duplicate_page(&self, offset: usize, limit: usize, policy: &Policy) -> Result<DuplicatePage> {
        let Self::Duplicates { id, groups, cancelled } = self else { return wrong() };
        let spare = |g: &Group| g.size * (g.members.len() as u64 - 1);
        let page = groups.iter().enumerate().skip(offset).take(limit).map(|(i, g)| DuplicateGroup {
            id: format!("d{i}"),
            bytes_each: g.size,
            reclaimable: spare(g),
            members: g
                .members
                .iter()
                .enumerate()
                .map(|(j, m)| DuplicateMember {
                    id: j as u32,
                    path: m.path.to_string_lossy().into_owned(),
                    modified_ms: filetime_to_ms(m.identity.modified),
                    suggested_keeper: j == 0,
                    protected_reason: protected(policy, &m.path, 0),
                })
                .collect(),
        });
        Ok(DuplicatePage {
            scan_id: id.clone(),
            total_groups: groups.len() as u64,
            reclaimable: groups.iter().map(spare).sum(),
            cancelled: *cancelled,
            groups: page.collect(),
        })
    }
}

fn protected(policy: &Policy, path: &std::path::Path, attributes: u32) -> Option<String> {
    if attributes & fs::ATTR_SYSTEM != 0 {
        return Some("a Windows system file".into());
    }
    policy.check(path, Purpose::Manual).err().map(|d| d.0.to_owned())
}
