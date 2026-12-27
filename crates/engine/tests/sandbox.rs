//! End-to-end safety tests, run on disposable CI machines (feature `sandbox-tests`).
//!
//! Every engine here is confined to its own temporary folder, so the policy refuses any change
//! outside files the test made itself.

use cleanzo_domain::*;
use cleanzo_engine::{Config, Engine};
use cleanzo_platform::folders::Folders;
use cleanzo_platform::fs as wfs;
use std::fs::{self, File, FileTimes, OpenOptions};
use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

struct Sandbox {
    _dir: tempfile::TempDir,
    root: PathBuf,
    engine: Arc<Engine>,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("cleanzo-test-").tempdir().unwrap();
        let root = wfs::canonical_dir(dir.path()).unwrap().join("box");
        Self::at(dir, root)
    }

    fn at(dir: tempfile::TempDir, root: PathBuf) -> Self {
        for d in [r"Users\me\AppData\Local\Temp", r"Users\me\AppData\LocalLow", r"Users\me\AppData\Roaming", r"Users\me\Documents", "Win"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let engine = Self::open(&root);
        Self { _dir: dir, root, engine }
    }

    fn open(root: &Path) -> Arc<Engine> {
        let me = root.join(r"Users\me");
        let folders = Folders {
            local: me.join(r"AppData\Local"),
            local_low: me.join(r"AppData\LocalLow"),
            roaming: me.join(r"AppData\Roaming"),
            personal: vec![me.join("Documents")],
            system: vec![root.join("Win")],
            profiles_root: root.join("Users"),
            start_menus: vec![],
            profile: me,
        };
        let data_dir = folders.local.join("Cleanzo");
        Engine::open(Config { folders, data_dir, confine: Some(root.to_path_buf()), sink: Box::new(|_| {}) }).unwrap()
    }

    fn local(&self, p: &str) -> PathBuf {
        self.root.join(r"Users\me\AppData\Local").join(p)
    }
    fn roaming(&self, p: &str) -> PathBuf {
        self.root.join(r"Users\me\AppData\Roaming").join(p)
    }
    fn docs(&self, p: &str) -> PathBuf {
        self.root.join(r"Users\me\Documents").join(p)
    }

    fn wait(&self, job: &str) -> JobProgress {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            let p = self.engine.job(job).unwrap();
            if p.state != JobState::Running {
                return p;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("job did not finish");
    }

    fn scan(&self, kind: ScanKind) -> String {
        let roots = match kind {
            ScanKind::Analysis | ScanKind::Duplicates => vec![self.engine.register_root(&self.root).unwrap()],
            _ => vec![],
        };
        let p = self.wait(&self.engine.start_scan(kind, &roots).unwrap());
        assert_eq!(p.state, JobState::Completed, "{:?}", p.error);
        p.result_id.unwrap()
    }

    fn summary(&self, kind: ScanKind) -> ScanSummary {
        self.engine.scan_summary(&self.scan(kind)).unwrap()
    }

    fn plan(&self, s: &ScanSummary, action: Action) -> PlanPreview {
        let selections = s.groups.iter().filter(|g| g.blocked_reason.is_none()).map(|g| all(&g.id)).collect();
        self.engine.create_plan(&PlanRequest { scan_id: s.scan_id.clone(), action, selections }).unwrap()
    }

    fn run(&self, p: &PlanPreview) -> CleanupReport {
        let job = self.engine.execute_plan(&p.plan_id, &p.digest).unwrap();
        let done = self.wait(&job);
        assert_eq!(done.state, JobState::Completed, "{:?}", done.error);
        self.engine.report(&job).unwrap()
    }
}

fn all(id: &str) -> GroupSelection {
    GroupSelection { group_id: id.into(), only: None, except: vec![] }
}

fn age(path: &Path, days: u64) {
    const BACKUP_SEMANTICS: u32 = 0x0200_0000; // lets a folder be opened too
    let t = SystemTime::now() - Duration::from_secs(days * 86_400);
    let f = OpenOptions::new().write(true).custom_flags(BACKUP_SEMANTICS).open(path).unwrap();
    f.set_times(FileTimes::new().set_modified(t).set_created(t)).unwrap();
}

fn old(path: PathBuf, bytes: usize) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, vec![b'x'; bytes]).unwrap();
    age(&path, 60);
    path
}

fn junction(link: &Path, target: &Path) {
    let out = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(out.status.success());
}

fn reasons(r: &CleanupReport) -> String {
    r.reasons.iter().map(|x| format!("{} x{}; ", x.reason, x.count)).collect()
}

#[test]
fn smart_clean_removes_only_idle_temp_files() {
    let s = Sandbox::new();
    let gone = [old(s.local(r"Temp\a.tmp"), 10), old(s.local(r"Temp\job\b.tmp"), 20), old(s.local(r"Temp\job\deep\c.tmp"), 30)];
    let mut kept = vec![old(s.docs("precious.txt"), 5)];
    // One fresh file keeps its whole folder.
    kept.push(old(s.local(r"Temp\active\old.tmp"), 1));
    fs::write(s.local(r"Temp\active\new.tmp"), "n").unwrap();
    kept.push(s.local(r"Temp\active\new.tmp"));
    // A recent copy with an old modified time counts as recent.
    let copied = s.local(r"Temp\copied.tmp");
    fs::write(&copied, "x").unwrap();
    let t = SystemTime::now() - Duration::from_secs(90 * 86_400);
    File::options().write(true).open(&copied).unwrap().set_times(FileTimes::new().set_modified(t)).unwrap();
    kept.push(copied);
    // Repositories, keys, links, read-only and hard-linked files stay.
    kept.push(old(s.local(r"Temp\repo\.git\HEAD"), 1));
    kept.push(old(s.local(r"Temp\repo\main.rs"), 1));
    kept.push(old(s.local(r"Temp\keys\passwords.kdbx"), 1));
    kept.push(old(s.local(r"Temp\linked\x.tmp"), 1));
    junction(&s.local(r"Temp\linked\docs"), &s.docs(""));
    junction(&s.local(r"Temp\docs"), &s.docs(""));
    let ro = old(s.local(r"Temp\ro.tmp"), 1);
    let mut perm = fs::metadata(&ro).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&ro, perm.clone()).unwrap();
    kept.push(ro.clone());
    let hard = old(s.docs("hard.txt"), 7);
    fs::hard_link(&hard, s.local(r"Temp\hard.tmp")).unwrap();
    kept.extend([hard, s.local(r"Temp\hard.tmp")]);

    let sum = s.summary(ScanKind::Smart);
    assert!(gone.iter().all(|p| p.exists()), "scanning must not change anything");
    assert_eq!(sum.groups.len(), 1);
    assert!(sum.groups[0].preselected);
    let r = s.run(&s.plan(&sum, Action::DeletePermanently));
    assert_eq!((r.removed_count, r.removed_bytes, r.failed_count), (3, 60, 0), "{}", reasons(&r));
    assert_eq!(r.skipped_count, 1, "the hard link: {}", reasons(&r));
    assert!(gone.iter().all(|p| !p.exists()));
    assert!(!s.local(r"Temp\job").exists(), "folders this run emptied go too");
    assert!(s.local("Temp").exists());
    for k in &kept {
        assert!(k.exists(), "{} was wrongly removed", k.display());
    }
    assert_eq!(s.engine.history().unwrap()[0].removed_count, 3);
    assert_eq!(s.engine.store().journal_count("done").unwrap(), 3);
}

#[test]
fn changes_after_the_scan_are_skipped() {
    let s = Sandbox::new();
    let [edited, replaced, open, vanished, streams, fine] =
        ["edited", "replaced", "open", "vanished", "streams", "fine"].map(|n| old(s.local(&format!(r"Temp\{n}.tmp")), 10));
    let plan = s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently);
    fs::write(&edited, "user work").unwrap();
    // Same name, size and times, but a different file.
    fs::rename(&replaced, s.root.join("moved.tmp")).unwrap();
    old(replaced.clone(), 10);
    fs::write(format!("{}:note", streams.display()), "hidden").unwrap();
    fs::remove_file(&vanished).unwrap();
    let _held = File::open(&open).unwrap();
    let r = s.run(&plan);
    assert_eq!((r.removed_count, r.skipped_count, r.failed_count), (1, 5, 0), "{}", reasons(&r));
    assert!(!fine.exists());
    for k in [&edited, &replaced, &open, &streams] {
        assert!(k.exists(), "{}", k.display());
    }
}

#[test]
fn attached_streams_present_at_scan_time_are_noticed() {
    let s = Sandbox::new();
    let f = s.local(r"Temp\notes.tmp");
    old(f.clone(), 10);
    fs::write(format!("{}:draft", f.display()), "hidden work").unwrap();
    age(&f, 60);
    let r = s.run(&s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently));
    assert_eq!((r.removed_count, r.skipped_count), (0, 1), "{}", reasons(&r));
    assert!(f.exists());
}

#[test]
fn a_swapped_parent_folder_cannot_redirect_deletion() {
    let s = Sandbox::new();
    old(s.local(r"Temp\job\report.txt"), 10);
    let victim = old(s.docs(r"job\report.txt"), 10);
    let plan = s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently);
    fs::rename(s.local(r"Temp\job"), s.root.join("old-job")).unwrap();
    junction(&s.local(r"Temp\job"), &s.docs("job"));
    let r = s.run(&plan);
    assert_eq!((r.removed_count, r.skipped_count), (0, 1), "{}", reasons(&r));
    assert!(victim.exists());
}

#[test]
fn plans_are_single_use_sealed_and_typed() {
    let s = Sandbox::new();
    old(s.local(r"Temp\a.tmp"), 10);
    let sum = s.summary(ScanKind::Smart);
    let req = |action, ids: &[&str]| PlanRequest { scan_id: sum.scan_id.clone(), action, selections: ids.iter().map(|i| all(i)).collect() };
    assert!(s.engine.create_plan(&req(Action::RecycleBin, &["g0"])).is_err());
    for bad in [&["g9"][..], &["g-1"], &["C:\\Windows"], &["g0", "g0"], &[]] {
        assert!(s.engine.create_plan(&req(Action::DeletePermanently, bad)).is_err(), "{bad:?}");
    }
    let p = s.plan(&sum, Action::DeletePermanently);
    assert!(s.engine.execute_plan(&p.plan_id, "forged").is_err());
    assert!(s.engine.execute_plan("nope", &p.digest).is_err());
    assert_eq!(s.run(&p).removed_count, 1);
    assert!(s.engine.execute_plan(&p.plan_id, &p.digest).is_err(), "a plan must not run twice");
    assert!(s.engine.scan_summary(&sum.scan_id).is_err(), "used results must not be offered again");
}

#[test]
fn an_exclusion_added_after_review_still_wins() {
    let s = Sandbox::new();
    let keep = old(s.local(r"Temp\keep\a.tmp"), 10);
    let plan = s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently);
    s.engine.add_exclusion(keep.parent().unwrap()).unwrap();
    assert_eq!(s.run(&plan).removed_count, 0);
    assert!(keep.exists());
    assert!(s.summary(ScanKind::Smart).groups.is_empty());
}

#[test]
fn quarantine_restores_exactly_and_never_overwrites() {
    let s = Sandbox::new();
    let a = old(s.local(r"Temp\job\a.tmp"), 10);
    let b = old(s.local(r"Temp\b.tmp"), 20);
    let modified = fs::metadata(&a).unwrap().modified().unwrap();
    let r = s.run(&s.plan(&s.summary(ScanKind::Smart), Action::Quarantine));
    assert_eq!((r.removed_count, r.removed_bytes), (2, 30), "{}", reasons(&r));
    assert!(!a.exists() && !b.exists());
    let held = s.engine.quarantine().unwrap();
    let id = |p: &Path| held.iter().find(|e| e.original_path == p.to_string_lossy()).unwrap().id.clone();

    // The parent folder is gone and must be recreated.
    fs::remove_dir(s.local(r"Temp\job")).unwrap();
    assert_eq!(s.engine.restore(&[id(&a)]).unwrap().len(), 0);
    assert_eq!(fs::read(&a).unwrap(), vec![b'x'; 10]);
    assert_eq!(fs::metadata(&a).unwrap().modified().unwrap(), modified);

    fs::write(&b, "newer file").unwrap();
    assert_eq!(s.engine.restore(&[id(&b)]).unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&b).unwrap(), "newer file");
    assert_eq!(s.engine.quarantine().unwrap().len(), 1);

    assert_eq!(s.engine.purge(&[id(&b)]).unwrap().len(), 0);
    assert!(s.engine.quarantine().unwrap().is_empty());
    assert_eq!(s.engine.purge(&[id(&b), "..\\..".into()]).unwrap().len(), 2);
    assert_eq!(fs::read_dir(s.local(r"Cleanzo\quarantine")).unwrap().count(), 0);
}

#[test]
fn restore_refuses_a_link_in_the_way() {
    let s = Sandbox::new();
    let a = old(s.local(r"Temp\job\a.tmp"), 10);
    s.run(&s.plan(&s.summary(ScanKind::Smart), Action::Quarantine));
    fs::remove_dir(a.parent().unwrap()).unwrap();
    junction(a.parent().unwrap(), &s.docs(""));
    let id = s.engine.quarantine().unwrap()[0].id.clone();
    assert_eq!(s.engine.restore(&[id]).unwrap().len(), 1);
    assert!(!s.docs("a.tmp").exists());
    assert_eq!(s.engine.quarantine().unwrap().len(), 1);
}

#[test]
fn leftovers_need_evidence_and_go_to_quarantine_whole() {
    let s = Sandbox::new();
    let app = |n: &str| s.roaming(n);
    let make = |n: &str, file: &str| {
        old(app(n).join(r"config\settings.ini"), 2 << 20);
        old(app(n).join(file), 100);
        age(&app(n).join("config"), 60);
        age(&app(n), 60);
    };
    make("Zyxoquil", "data.bin"); // seen installed earlier
    make("Qwyvernix", "data.bin"); // never seen
    make("Vortaplex", "tool.exe"); // may be portable
    make("Krynzoid", "wallet.dat"); // sensitive
    let seen = |n: &str| (n.to_lowercase(), n.to_owned(), "Test Vendor".to_owned());
    s.engine.store().observe_apps(&[seen("Zyxoquil"), seen("Vortaplex"), seen("Krynzoid")]).unwrap();

    let sum = s.summary(ScanKind::Leftovers);
    let get = |n: &str| sum.groups.iter().find(|g| g.title == n).unwrap_or_else(|| panic!("{n} missing"));
    assert!(sum.groups.iter().all(|g| !g.preselected));
    let req = |g: &CandidateGroup, action| PlanRequest { scan_id: sum.scan_id.clone(), action, selections: vec![all(&g.id)] };
    for n in ["Qwyvernix", "Vortaplex", "Krynzoid"] {
        assert!(get(n).blocked_reason.is_some(), "{n}");
        assert!(s.engine.create_plan(&req(get(n), Action::Quarantine)).is_err());
    }
    let g = get("Zyxoquil");
    assert_eq!(g.blocked_reason, None);
    assert!(s.engine.create_plan(&req(g, Action::DeletePermanently)).is_err(), "leftovers must never be deleted directly");
    let r = s.run(&s.engine.create_plan(&req(g, Action::Quarantine)).unwrap());
    assert_eq!(r.removed_count, 1, "{}", reasons(&r));
    assert!(!app("Zyxoquil").exists());
    let id = s.engine.quarantine().unwrap()[0].id.clone();
    assert_eq!(s.engine.restore(&[id]).unwrap().len(), 0);
    assert_eq!(fs::metadata(app("Zyxoquil").join(r"config\settings.ini")).unwrap().len(), 2 << 20);

    // Used again after review: it must stay.
    let sum = s.summary(ScanKind::Leftovers);
    let g = sum.groups.iter().find(|g| g.title == "Zyxoquil").unwrap();
    let again = PlanRequest { scan_id: sum.scan_id.clone(), action: Action::Quarantine, selections: vec![all(&g.id)] };
    let plan = s.engine.create_plan(&again).unwrap();
    fs::write(app("Zyxoquil").join(r"config\new.txt"), "back in use").unwrap();
    assert_eq!(s.run(&plan).removed_count, 0);
    assert!(app("Zyxoquil").exists());
}

#[test]
fn duplicates_always_keep_a_copy() {
    let s = Sandbox::new();
    let body = vec![7u8; 2 << 20];
    let mut near = body.clone();
    near[600_000] = 8; // differs only between the sampled blocks
    for n in ["a.bin", "b.bin", "c.bin"] {
        fs::write(s.docs(n), &body).unwrap();
    }
    fs::write(s.docs("near.bin"), &near).unwrap();
    fs::hard_link(s.docs("a.bin"), s.docs("a-link.bin")).unwrap();
    let id = s.scan(ScanKind::Duplicates);
    let page = s.engine.duplicates(&id, 0, 10).unwrap();
    assert_eq!(page.total_groups, 1);
    let g = &page.groups[0];
    assert_eq!(g.members.len(), 3, "hard links and near matches are not duplicates");
    let req = |ids: Vec<u32>, action| PlanRequest {
        scan_id: id.clone(),
        action,
        selections: vec![GroupSelection { group_id: g.id.clone(), only: Some(ids), except: vec![] }],
    };
    assert!(s.engine.create_plan(&req(vec![0, 1, 2], Action::RecycleBin)).is_err());
    assert!(s.engine.create_plan(&req(vec![1], Action::DeletePermanently)).is_err());

    // The keeper changes after review: nothing may be removed.
    let plan = s.engine.create_plan(&req(vec![1, 2], Action::RecycleBin)).unwrap();
    fs::write(&g.members[0].path, "changed").unwrap();
    let r = s.run(&plan);
    assert_eq!((r.removed_count, r.skipped_count), (0, 2), "{}", reasons(&r));
}

#[test]
fn recycling_a_duplicate_is_confirmed() {
    let s = Sandbox::new();
    for n in ["cleanzo-self-test-1.bin", "cleanzo-self-test-2.bin"] {
        fs::write(s.docs(n), vec![9u8; 1 << 20]).unwrap();
    }
    let id = s.scan(ScanKind::Duplicates);
    let g = s.engine.duplicates(&id, 0, 1).unwrap().groups.remove(0);
    let sel = GroupSelection { group_id: g.id.clone(), only: Some(vec![1]), except: vec![] };
    let plan = s.engine.create_plan(&PlanRequest { scan_id: id, action: Action::RecycleBin, selections: vec![sel] }).unwrap();
    let r = s.run(&plan);
    assert_eq!(r.removed_count, 1, "{}", reasons(&r));
    assert!(Path::new(&g.members[0].path).exists() && !Path::new(&g.members[1].path).exists());
}

#[test]
fn large_file_plans_need_explicit_files_and_respect_protection() {
    let s = Sandbox::new();
    fs::write(s.docs("movie.mkv"), vec![1u8; 2 << 20]).unwrap();
    fs::create_dir_all(s.root.join(r"Win\System32")).unwrap();
    fs::write(s.root.join(r"Win\System32\core.dll"), vec![1u8; 3 << 20]).unwrap();
    let id = s.scan(ScanKind::Analysis);
    let q = LargeFileQuery {
        scan_id: id.clone(),
        min_bytes: 0,
        search: String::new(),
        extensions: vec![],
        older_than_days: 0,
        sort: SortKey::Size,
        offset: 0,
        limit: 10,
    };
    let page = s.engine.large_files(&q).unwrap();
    assert_eq!(page.total, 2);
    assert!(page.items[0].protected_reason.is_some() && page.items[1].protected_reason.is_none());
    assert_eq!(s.engine.large_files(&LargeFileQuery { extensions: vec!["mkv".into()], ..q }).unwrap().total, 1);
    let plan = |only| {
        s.engine.create_plan(&PlanRequest {
            scan_id: id.clone(),
            action: Action::RecycleBin,
            selections: vec![GroupSelection { group_id: "files".into(), only, except: vec![] }],
        })
    };
    assert!(plan(None).is_err(), "no select-all for personal files");
    assert!(plan(Some(vec![page.items[0].id])).is_err(), "system files stay protected");
    assert_eq!(plan(Some(vec![page.items[1].id])).unwrap().item_count, 1);
    assert_eq!(s.engine.folder(&id, 0).unwrap().children.len(), 2);
    assert!(s.engine.folder(&id, 9999).is_err());
}

#[test]
fn an_interrupted_move_is_reconciled_on_start() {
    let s = Sandbox::new();
    let a = old(s.local(r"Temp\a.tmp"), 10);
    s.run(&s.plan(&s.summary(ScanKind::Smart), Action::Quarantine));
    let id = s.engine.quarantine().unwrap()[0].id.clone();
    // As if power failed after the move but before the result was saved.
    s.engine.store().set_quarantine_state(&id, QuarantineState::Pending).unwrap();
    s.engine.store().journal_intent("p", "delete", &[a.to_string_lossy().into_owned()]).unwrap();
    let again = Sandbox::open(&s.root);
    assert_eq!(again.quarantine().unwrap()[0].state, QuarantineState::Held);
    assert!(again.store().unfinished().unwrap().is_empty());
    assert_eq!(again.restore(&[id]).unwrap().len(), 0);
    assert!(a.exists());
}

#[test]
fn a_damaged_journal_turns_cleaning_off() {
    let s = Sandbox::new();
    let root = s.root.join("second");
    let db = root.join(r"Users\me\AppData\Local\Cleanzo");
    fs::create_dir_all(&db).unwrap();
    fs::write(db.join("cleanzo.db"), vec![1u8; 9000]).unwrap();
    let e = Sandbox::open(&root);
    assert!(e.dashboard().unwrap().mutation_disabled.is_some());
    assert!(e.restore(&["x".into()]).is_err());
    assert_eq!(fs::metadata(db.join("cleanzo.db")).unwrap().len(), 9000, "the damaged file is evidence and stays");
}

#[test]
fn the_sandbox_never_empties_the_real_bin() {
    let s = Sandbox::new();
    let (_, ticket) = s.engine.prepare_empty_bin().unwrap();
    assert!(s.engine.empty_bin(&ticket).is_err());
}

/// Large caches must stay fast.
#[test]
fn cleans_twenty_thousand_files_quickly() {
    let s = Sandbox::new();
    for d in 0..100 {
        for f in 0..200 {
            old(s.local(&format!(r"D3DSCache\{d}\{f}.bin")), 100);
        }
    }
    let t = Instant::now();
    let sum = s.summary(ScanKind::Smart);
    let scan = t.elapsed();
    let r = s.run(&s.plan(&sum, Action::DeletePermanently));
    println!("scan {scan:?}, clean {:?}", t.elapsed() - scan);
    assert_eq!(r.removed_count, 20_000, "{}", reasons(&r));
    assert!(t.elapsed() < Duration::from_secs(60));
}

#[test]
fn only_folders_emptied_by_the_run_are_removed() {
    let s = Sandbox::new();
    old(s.local(r"Temp\a\b\c\x.tmp"), 10);
    old(s.local(r"Temp\a\stay\y.tmp"), 10);
    fs::create_dir_all(s.local(r"Temp\never-used")).unwrap();
    old(s.local(r"D3DSCache\app\z.bin"), 10);
    let plan = s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently);
    fs::write(s.local(r"Temp\a\stay\new.txt"), "arrived after the scan").unwrap();
    s.run(&plan);
    assert!(!s.local(r"Temp\a\b").exists());
    assert!(s.local(r"Temp\a\stay\new.txt").exists());
    assert!(s.local(r"Temp\never-used").exists());
    assert!(s.local(r"D3DSCache\app").exists(), "caches keep their folders");
}

#[test]
fn a_clean_uses_up_both_smart_and_deep_results() {
    let s = Sandbox::new();
    old(s.local(r"Temp\a.tmp"), 10);
    let deep = s.summary(ScanKind::Deep);
    s.run(&s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently));
    assert!(s.engine.scan_summary(&deep.scan_id).is_err());
}

#[test]
fn closing_an_app_unlocks_its_group_without_a_new_scan() {
    let s = Sandbox::new();
    old(s.local(r"go-build\ab\x"), 10);
    let exe = s.root.join("go.exe");
    fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
    let mut app = std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    let sum = s.summary(ScanKind::Deep);
    let req = PlanRequest { scan_id: sum.scan_id.clone(), action: Action::DeletePermanently, selections: vec![all("g0")] };
    let refused = s.engine.create_plan(&req).is_err();
    app.kill().unwrap();
    app.wait().unwrap();
    assert!(sum.groups[0].blocked_reason.is_some() && refused);
    assert_eq!(s.engine.scan_summary(&sum.scan_id).unwrap().groups[0].blocked_reason, None);
    assert_eq!(s.run(&s.engine.create_plan(&req).unwrap()).removed_count, 1);
}

fn sizes(e: &Engine, id: &str) -> (u64, Option<i64>) {
    let view = e.folder(id, 0).unwrap();
    let users = view.children.iter().find(|c| c.name == "Users").unwrap();
    (users.bytes, users.change)
}

#[test]
fn saved_scans_survive_a_restart_and_show_growth() {
    let s = Sandbox::new();
    fs::write(s.docs("film.mkv"), vec![1u8; 3 << 20]).unwrap();
    let id = s.scan(ScanKind::Analysis);
    let (before, change) = sizes(&s.engine, &id);
    assert_eq!(change, None);

    let again = Sandbox::open(&s.root);
    let list = again.saved_scans();
    assert_eq!((list.len(), list[0].id.as_str(), list[0].connected), (1, id.as_str(), true));
    assert!(again.folder(&id, 0).is_err(), "nothing is loaded until it is asked for");
    assert_eq!(again.open_scan(&id).unwrap(), id);
    assert_eq!(sizes(&again, &id).0, before);
    assert!(!again.analysis_summary(&id).unwrap().cleaned_since);

    // Scan again by the old scan's ID, after the folder grew.
    fs::write(s.docs("more.mkv"), vec![1u8; 2 << 20]).unwrap();
    let job = again.start_scan(ScanKind::Analysis, std::slice::from_ref(&id)).unwrap();
    while again.job(&job).unwrap().state == JobState::Running {
        std::thread::sleep(Duration::from_millis(5));
    }
    let new = again.job(&job).unwrap().result_id.unwrap();
    let grown = sizes(&again, &new).1.unwrap();
    assert!((2 << 20..3 << 20).contains(&grown), "{grown}");
    assert!(again.analysis_summary(&new).unwrap().previous_ms.is_some());
    assert_eq!(again.saved_scans().len(), 1);

    // Turning the setting off removes them.
    again.save_settings(Settings { keep_scans: false, ..Default::default() }).unwrap();
    assert!(again.saved_scans().is_empty());
}

#[test]
fn large_files_from_a_saved_scan_are_still_verified_and_the_list_carries_on() {
    let s = Sandbox::new();
    for (n, mb) in [("one.mkv", 4), ("two.mkv", 3), ("three.mkv", 2)] {
        fs::write(s.docs(n), vec![1u8; mb << 20]).unwrap();
    }
    let id = s.scan(ScanKind::Analysis);
    let e = Sandbox::open(&s.root);
    e.open_scan(&id).unwrap();
    // Changed since it was saved: must stay. The other one is unchanged.
    fs::write(s.docs("one.mkv"), vec![2u8; 4 << 20]).unwrap();
    let sel = GroupSelection { group_id: "files".into(), only: Some(vec![0, 1]), except: vec![] };
    let plan = e.create_plan(&PlanRequest { scan_id: id.clone(), action: Action::RecycleBin, selections: vec![sel] }).unwrap();
    assert_eq!(plan.paths.len(), 2);
    let job = e.execute_plan(&plan.plan_id, &plan.digest).unwrap();
    while e.job(&job).unwrap().state == JobState::Running {
        std::thread::sleep(Duration::from_millis(5));
    }
    let r = e.report(&job).unwrap();
    assert_eq!((r.removed_count, r.skipped_count), (1, 1), "{}", reasons(&r));
    assert!(s.docs("one.mkv").exists() && !s.docs("two.mkv").exists());
    let next = r.next_scan_id.unwrap();
    assert!(e.folder(&id, 0).is_err(), "old item numbers must not be used again");
    let q = |scan_id| LargeFileQuery {
        scan_id,
        min_bytes: 0,
        search: "mkv".into(),
        extensions: vec![],
        older_than_days: 0,
        sort: SortKey::Size,
        offset: 0,
        limit: 10,
    };
    let names: Vec<_> = e.large_files(&q(next.clone())).unwrap().items.into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["one.mkv", "three.mkv"]);
    assert_eq!(e.saved_scans()[0].id, next);
    assert!(!e.analysis_summary(&next).unwrap().cleaned_since);
}

#[test]
fn repair_brings_back_quarantine_and_exclusions() {
    let s = Sandbox::new();
    let a = old(s.local(r"Temp\job\a.tmp"), 10);
    let precious = s.docs("");
    s.engine.add_exclusion(&precious).unwrap();
    s.run(&s.plan(&s.summary(ScanKind::Smart), Action::Quarantine));
    let data = s.local("Cleanzo");
    let Sandbox { _dir, root, engine } = s;
    drop(engine);
    for tail in ["-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("cleanzo.db{tail}")));
    }
    fs::write(data.join("cleanzo.db"), vec![3u8; 9000]).unwrap();

    let e = Sandbox::open(&root);
    assert!(e.dashboard().unwrap().mutation_disabled.is_some());
    assert!(e.repair().unwrap().contains("were kept"));
    assert!(e.dashboard().unwrap().mutation_disabled.is_none());
    assert_eq!(e.exclusions().unwrap().len(), 1);
    let held = e.quarantine().unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(e.restore(&[held[0].id.clone()]).unwrap().len(), 0);
    assert_eq!(fs::read(&a).unwrap(), vec![b'x'; 10]);
    let aside = fs::read_dir(&data).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("damaged-")).unwrap();
    assert_eq!(aside.metadata().unwrap().len(), 9000, "the damaged file is set aside, not deleted");
}

#[test]
fn quarantine_respects_its_limit_and_missing_items_can_be_dismissed() {
    let s = Sandbox::new();
    s.engine.save_settings(Settings { quarantine_cap_mb: 256, ..Default::default() }).unwrap();
    let files: Vec<_> = (0..3).map(|i| old(s.local(&format!(r"Temp\{i}.tmp")), 100 << 20)).collect();
    let r = s.run(&s.plan(&s.summary(ScanKind::Smart), Action::Quarantine));
    assert_eq!((r.removed_count, r.skipped_count), (2, 1), "{}", reasons(&r));
    assert_eq!(files.iter().filter(|f| f.exists()).count(), 1, "nothing is deleted when quarantine is full");
    assert_eq!(s.engine.history().unwrap().len(), 1);

    let one = s.engine.quarantine().unwrap()[0].clone();
    fs::remove_file(s.local(r"Cleanzo\quarantine").join(&one.batch_id).join(&one.id)).unwrap();
    assert_eq!(s.engine.restore(std::slice::from_ref(&one.id)).unwrap().len(), 1);
    assert_eq!(s.engine.purge(&[one.id]).unwrap().len(), 0);
    assert_eq!(s.engine.quarantine().unwrap().len(), 1);
}

#[test]
fn stopping_midway_leaves_the_rest_untouched() {
    let s = Sandbox::new();
    for i in 0..5000 {
        old(s.local(&format!(r"D3DSCache\{}\{i}.bin", i % 20)), 10);
    }
    let p = s.plan(&s.summary(ScanKind::Smart), Action::DeletePermanently);
    let job = s.engine.execute_plan(&p.plan_id, &p.digest).unwrap();
    assert!(s.engine.is_changing_files());
    while s.engine.job(&job).unwrap().items == 0 && s.engine.job(&job).unwrap().state == JobState::Running {
        std::thread::yield_now();
    }
    s.engine.cancel(&job);
    s.wait(&job);
    let r = s.engine.report(&job).unwrap();
    let left = count_files(&s.local("D3DSCache"));
    assert_eq!(r.removed_count + left, 5000);
    assert_eq!(s.engine.store().journal_count("done").unwrap(), r.removed_count);
    assert!(!s.engine.is_changing_files());
}

fn count_files(dir: &Path) -> u64 {
    fs::read_dir(dir).unwrap().flatten().map(|e| if e.file_type().unwrap().is_dir() { count_files(&e.path()) } else { 1 }).sum()
}

/// Runs in a second process that the next test kills. Does nothing on its own.
#[test]
fn helper_process_that_gets_killed() {
    let Some(root) = std::env::var_os("CLEANZO_CRASH_ROOT").map(PathBuf::from) else { return };
    let s = Sandbox { _dir: tempfile::tempdir().unwrap(), engine: Sandbox::open(&root), root };
    let p = s.plan(&s.summary(ScanKind::Smart), Action::Quarantine);
    s.engine.execute_plan(&p.plan_id, &p.digest).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_crash_in_the_middle_loses_nothing() {
    const FILES: u64 = 3000;
    for pause in [1, 60, 250] {
        let s = Sandbox::new();
        for i in 0..FILES {
            old(s.local(&format!(r"D3DSCache\{}\{i}.bin", i % 20)), 10);
        }
        let Sandbox { _dir, root, engine } = s;
        drop(engine);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "helper_process_that_gets_killed"])
            .env("CLEANZO_CRASH_ROOT", &root)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let cache = root.join(r"Users\me\AppData\Local\D3DSCache");
        let start = Instant::now();
        while count_files(&cache) == FILES {
            assert!(start.elapsed() < Duration::from_secs(40), "the helper never started moving files");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(pause));
        child.kill().unwrap();
        child.wait().unwrap();

        let e = Sandbox::open(&root);
        let held = e.quarantine().unwrap();
        let left = count_files(&cache);
        println!("killed after {pause} ms: {left} in place, {} in quarantine", held.len());
        assert!(held.iter().all(|h| h.state == QuarantineState::Held));
        assert_eq!(left + held.len() as u64, FILES, "every file is in place or in quarantine");
        assert!(e.store().unfinished().unwrap().is_empty());
        assert_eq!(e.restore(&held.iter().map(|h| h.id.clone()).collect::<Vec<_>>()).unwrap().len(), 0);
        assert_eq!(count_files(&cache), FILES);
    }
}

/// A small virtual drive. Needs administrator rights, which the CI machines give.
struct Drive {
    file: PathBuf,
    letter: char,
}

impl Drive {
    fn new(dir: &Path, letter: char, format: &str) -> Self {
        let file = dir.join(format!("{letter}.vhd"));
        let d = Self { file, letter };
        d.diskpart(&format!(
            "create vdisk file=\"{0}\" maximum=128 type=fixed\nselect vdisk file=\"{0}\"\nattach vdisk\ncreate partition primary\nformat fs={format} quick\nassign letter={letter}\n",
            d.file.display()
        ));
        let root = PathBuf::from(format!("{letter}:\\"));
        let start = Instant::now();
        while fs::read_dir(&root).is_err() {
            assert!(start.elapsed() < Duration::from_secs(20), "the virtual drive did not appear");
            std::thread::sleep(Duration::from_millis(100));
        }
        d
    }

    fn diskpart(&self, script: &str) {
        let path = self.file.with_extension("txt");
        fs::write(&path, script).unwrap();
        let out = std::process::Command::new("diskpart").arg("/s").arg(&path).output().unwrap();
        println!("{}", String::from_utf8_lossy(&out.stdout));
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        self.diskpart(&format!("select vdisk file=\"{}\"\ndetach vdisk\n", self.file.display()));
    }
}

#[test]
fn drives_without_file_ids_can_be_measured_but_not_changed() {
    let t = tempfile::tempdir().unwrap();
    let d = Drive::new(t.path(), 'X', "exfat");
    let root = PathBuf::from(format!("{}:\\", d.letter));
    fs::create_dir(root.join("clips")).unwrap();
    fs::write(root.join(r"clips\a.mkv"), vec![1u8; 2 << 20]).unwrap();
    let s = Sandbox::new();
    let p = s.wait(&s.engine.start_scan(ScanKind::Analysis, &[s.engine.register_root(&root).unwrap()]).unwrap());
    assert_eq!(p.state, JobState::Completed, "{:?}", p.error);
    let id = p.result_id.unwrap();
    assert!(s.engine.folder(&id, 0).unwrap().children.iter().any(|c| c.name == "clips" && c.bytes == 2 << 20));
    let q = LargeFileQuery {
        scan_id: id,
        min_bytes: 0,
        search: "a.mkv".into(),
        extensions: vec![],
        older_than_days: 0,
        sort: SortKey::Size,
        offset: 0,
        limit: 10,
    };
    assert!(s.engine.large_files(&q).unwrap().items[0].protected_reason.is_some());
}

#[test]
fn a_full_drive_never_costs_a_file() {
    let t = tempfile::tempdir().unwrap();
    let d = Drive::new(t.path(), 'Y', "ntfs");
    let root = PathBuf::from(format!("{}:\\box", d.letter));
    fs::create_dir(&root).unwrap();
    {
        let s = Sandbox::at(tempfile::tempdir().unwrap(), root.clone());
        for i in 0..400 {
            old(s.local(&format!(r"Temp\{i}.tmp")), 5000);
        }
        let plan = s.plan(&s.summary(ScanKind::Smart), Action::Quarantine);
        // Fill the drive to the last byte.
        let mut filler = File::create(root.join("filler")).unwrap();
        for size in [1 << 20, 4096, 512] {
            while std::io::Write::write_all(&mut filler, &vec![0u8; size]).is_ok() {}
        }
        drop(filler);
        let job = s.engine.execute_plan(&plan.plan_id, &plan.digest).unwrap();
        let end = s.wait(&job);
        let off = s.engine.dashboard().unwrap().mutation_disabled;
        println!("full drive: {:?} {:?}, cleaning off: {off:?}", end.state, end.error);
        fs::remove_file(root.join("filler")).unwrap();
        if off.is_some() {
            s.engine.repair().unwrap();
        }
        // Nothing waits for a restart: every file is in place or listed.
        let left = count_files(&s.local("Temp"));
        assert_eq!(left + s.engine.quarantine().unwrap().len() as u64, 400);
    }
    let e = Sandbox::open(&root);
    assert!(e.dashboard().unwrap().mutation_disabled.is_none());
    let left = count_files(&root.join(r"Users\me\AppData\Local\Temp"));
    let held = e.quarantine().unwrap();
    assert_eq!(left + held.len() as u64, 400);
    assert_eq!(e.restore(&held.iter().map(|h| h.id.clone()).collect::<Vec<_>>()).unwrap().len(), 0);
}
