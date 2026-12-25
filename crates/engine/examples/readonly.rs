//! Read-only check against the real machine: scans, prints totals, changes nothing.
//!
//! The engine is confined to its own empty data folder, so the policy refuses every other change
//! even if this file were wrong. Usage: `readonly <empty data folder> [folder to analyze]`

use cleanzo_domain::*;
use cleanzo_engine::{Config, Engine};
use cleanzo_platform::folders::Folders;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let data_dir = args.next().expect("an empty data folder");
    let folders = Folders::current().unwrap();
    let mb = |b: u64| b >> 20;
    let engine = Engine::open(Config { folders, confine: Some(data_dir.clone()), data_dir, sink: Box::new(|_| {}) }).unwrap();
    let run = |kind, roots: &[String]| {
        let job = engine.start_scan(kind, roots).unwrap();
        let mut next = 10_000;
        loop {
            let p = engine.job(&job).unwrap();
            if p.state != JobState::Running {
                println!("\n{kind:?}: {:?} in {} ms {}", p.state, p.elapsed_ms, p.error.unwrap_or_default());
                return p.result_id;
            }
            if p.elapsed_ms >= next {
                println!("  {} s: {} items, {} MB", next / 1000, p.items, mb(p.bytes));
                next += 10_000;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    for v in engine.volumes() {
        println!("{} {} {} MB free of {} MB", v.mount, v.file_system, mb(v.free_bytes), mb(v.total_bytes));
    }
    for d in engine.disk_health() {
        println!("disk: {}, {}, {}, {}", d.media_type, d.bus_type, mb(d.size_bytes), d.health);
    }
    let folder = args.next();
    // With a folder, only that folder is measured.
    for kind in [ScanKind::Deep, ScanKind::Leftovers].into_iter().filter(|_| folder.is_none()) {
        let Some(id) = run(kind, &[]) else { continue };
        let s = engine.scan_summary(&id).unwrap();
        for g in &s.groups {
            println!(
                "  {} | {} files, {} MB | selected {} | {}",
                g.title,
                g.item_count,
                mb(g.bytes),
                g.preselected,
                g.blocked_reason.as_deref().unwrap_or("ok")
            );
        }
        println!("  protected {}, unreadable {}", s.protected_count, s.inaccessible_count);
    }
    if let Some(root) = folder {
        let root = engine.register_root(&root).unwrap();
        if let Some(id) = run(ScanKind::Analysis, &[root]) {
            let a = engine.analysis_summary(&id).unwrap();
            println!(
                "  {} files, {} folders, {} MB, unreadable {}, hard-linked {} MB",
                a.files,
                a.folders,
                mb(a.bytes),
                a.inaccessible,
                mb(a.hard_link_bytes)
            );
        }
    }
}
