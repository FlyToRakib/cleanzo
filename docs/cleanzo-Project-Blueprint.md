# Diskzoo — Windows Storage Cleaner & Optimizer
## Product Requirements, System Architecture & Development Blueprint

Version: 0.1 (proposed)
Product owner: Degird
Working name: Diskzoo
Tagline: Clean smarter. Store better. Stay protected.
Platform: Windows desktop, local-first

## 1. Product vision

Build a small, fast, premium Windows storage management application that discovers what consumes disk space, identifies genuinely disposable files, detects leftover data from uninstalled applications, and helps users recover space without unnecessarily risking their system or personal data.

Diskzoo is not a generic aggressive PC booster. It is a storage intelligence, safe cleanup and optimization utility.

Core principles:
- Safety first, then storage recovery, then speed.
- Explain what will be cleaned, why, where it lives, and the consequences.
- Never equate "old", "large", "unused", or "unrecognized" with safe to delete.
- Scan is read-only. Cleanup requires a separately approved, validated plan.
- Personal data is never selected for automatic deletion.
- Unknown or ambiguous targets fail closed.
- Core functionality works offline. No account, server, AI model or paid API is required.
- Use Windows-supported cleanup facilities for OS-managed resources.
- No claims of guaranteed recovery, zero risk, or improved performance merely from deleting files.

## 2. Product scope

### Essential features (v1)
- Dashboard showing drive capacity, free space, categories, recent scans and cleanup history.
- Smart Clean: verified disposable temp files and application caches.
- Deep Clean: review additional supported cache and diagnostic categories, with risk and impact disclosure.
- App Leftovers: identify likely remnants of previously uninstalled applications.
- Storage Analyzer: directory tree, treemap, size breakdown and largest folders/files.
- Large File Finder: filter by drive, size, dates, extensions and locations.
- Duplicate Finder: identical-file discovery with verified content and explicit selection.
- Recycle Bin: review and empty through Windows Shell.
- Cleanup preview, exclusions, cancellation, history and eligible file restoration.
- Settings: scan limits, safety preferences, theme and privacy.
- Windows 11 x64 first. Test Windows 10 22H2 as a compatibility target where feasible; do not imply Microsoft security support. ARM64 later.

### Subsequent releases
- Scheduled safe cleanup, low-space notifications and optional tray mode.
- Developer cache adapters, installed-app storage insights, disk health integration.
- Windows-supported component cleanup, optional drive optimization shortcuts, system-managed storage insights.
- User-managed external drive analysis and compatible removable-volume cleanup.
- Advanced rule catalog, exportable reports, accessibility/localization.

### Explicit non-goals
- Registry cleaner, RAM booster, driver remover, service disabler, forced app uninstaller, antivirus, partition editor, data recovery utility, secure erasure or generic file shredder.
- Deleting shared runtime dependencies, installer caches, Windows system files, restore points, hibernation/pagefile or arbitrary app data.
- Disabling Windows Update, Defender, indexing, TRIM, or Windows security.
- Making automated decisions from an LLM or uploading filesystem contents.

## 3. Technology stack

| Layer | Primary choice |
|---|---|
| Desktop shell | Tauri 2, Microsoft Edge WebView2 |
| Native engine | Stable Rust, Cargo workspace |
| Frontend | React, TypeScript, Vite, pnpm |
| Design | Tailwind CSS 4, shadcn/ui, Radix primitives, Lucide icons, Motion |
| State | Zustand for UI; TanStack Query or typed command wrappers for query state |
| Charts | Apache ECharts (donut, treemap, bar); virtualized file lists |
| Windows APIs | windows crate (windows-rs), narrowly scoped Win32/COM interop |
| Traversal | Custom handle-aware Win32 scanner; walkdir only for safe noncritical traversal |
| Worker runtime | Tokio for orchestration, bounded Rayon/thread pool for CPU and file work |
| Duplicate detection | BLAKE3, byte-for-byte confirmation before destructive action |
| Persistence | SQLite via rusqlite (bundled), migrations, WAL with bounded cache |
| IPC contracts | serde, typed TypeScript DTOs (generate or validate against Rust schema) |
| Error handling/logging | thiserror, tracing; structured, rotated local logs |
| Testing | cargo test, proptest, cargo-fuzz, Vitest, Testing Library, Windows VM tests |
| Packaging | Tauri NSIS installer, optional MSI for enterprise later |
| Distribution | Authenticode-sign executable/installer/helper; signed Tauri updates |
| CI/CD | GitHub Actions Windows runners, pnpm lockfile, Cargo.lock, signed releases |

Rust + Tauri is preferred over Electron for a native Windows utility because a small backend and system WebView can avoid bundling Chromium and Node.js. Measure the total footprint, including WebView2 processes. Keep safety-critical filesystem logic entirely in Rust, not JavaScript.

## 4. High-level architecture

React UI / local WebView
  -> restricted, typed Tauri IPC
  -> application orchestration / job manager
       -> volume discovery and storage scanner
       -> application inventory and ownership resolver
       -> rule catalog and candidate classifier
       -> safety policy and cleanup plan builder
       -> native cleanup / quarantine / restore executor
       -> duplicate finder and storage analyzer
       -> history / local SQLite repository
       -> optional scheduler (later)
       -> narrowly scoped elevated helper (only when necessary)
  -> Windows filesystem / Shell / supported OS facilities

Architecture is modular, with an explicit separation between discovery, classification, authorization and mutation.

The scanner cannot delete. The rule engine cannot execute arbitrary commands. The UI cannot submit an arbitrary filesystem path for deletion. Only the native execution service can modify approved candidate identities after revalidation.

## 5. Repository and module structure

- apps/desktop/ — React/Vite frontend, routes, UI components, typed IPC client.
- apps/desktop/src-tauri/ — Tauri bootstrap, commands, capabilities, configuration.
- crates/domain/ — shared DTOs, candidate model, errors, policies.
- crates/windows-platform/ — Win32 handles, volume IDs, known folders, metadata, Shell, Windows inventory.
- crates/scanner/ — bounded traversal, aggregation, scan snapshots, cancellations.
- crates/app-inventory/ — installed software, package identities, ownership evidence and observed changes.
- crates/rules/ — rule schema, validation, bundled catalog, matching and compatibility.
- crates/safety/ — protected paths, risk classification, plan validation, revalidation.
- crates/cleanup/ — handle-bound execution, quarantine, restore, journaling.
- crates/duplicates/ — size grouping, hashing, byte comparison.
- crates/storage-insights/ — trees, allocation estimates, top files, category summaries.
- crates/persistence/ — SQLite repositories, migrations and retention.
- crates/job-manager/ — worker pools, progress, cancellation and process lifecycle.
- crates/elevated-helper/ — isolated, constrained native binary for approved privileged operations (later).
- rules/builtin/ — versioned, curated rule definitions and fixtures.
- tests/fixtures/, tests/windows-vm/ — synthetic filesystems, integration and failure tests.
- docs/ — product spec, threat model, rule authoring, release and recovery documentation.
- .github/workflows/ — CI, reproducible build checks and release signing.
- Cargo.toml, pnpm-workspace.yaml, README.md, SECURITY.md.

Start with only the needed crates; the list establishes logical boundaries, not a requirement to over-engineer the first implementation.

## 6. Windows-native scan engine

### Discovery
Use Windows volume APIs (GetLogicalDriveStringsW, GetDriveTypeW, GetVolumeInformationW, GetDiskFreeSpaceExW or volume enumeration) to identify mounted volumes, capability flags, labels, filesystem types and capacity. Use stable volume identity rather than drive letters alone. Resolve profile and system directories via Windows Known Folder APIs and system APIs, not hardcoded C: paths.

Default to the signed-in user's accessible local fixed volumes. Do not enumerate other user profiles, network shares, disconnected drives, system-reserved partitions, or removable devices for automatic cleanup.

### Traversal
- Iterative traversal with bounded worker queues; avoid unbounded recursion and concurrency.
- Enumerate directory entries with native metadata APIs; open handles only where needed.
- Collect path, volume identity, file ID when supported, size, allocation estimate, attributes, timestamps, reparse tag, link count, ownership evidence and access status.
- Never follow junctions, symbolic links, mount points or unknown reparse points by default.
- Skip offline/cloud placeholders without reading content or triggering hydration.
- Treat inaccessible folders as skipped, not empty. Do not modify ACLs.
- Preserve Windows UTF-16 filenames and support long paths; use safe display escaping.
- Stream incremental scan batches; perform expensive hashing only on demand.
- Use bounded, per-volume concurrency with adaptive disk I/O throttling.
- Separate fast targeted scans from full-volume analysis. Allow cancel/pause and show meaningful progress.

### Storage accounting
Calculate logical sizes, estimated allocated bytes and actual drive free space separately. Account for compression, sparse files, hard links, filesystem limitations and inaccessible entries. Deduplicate physical file identities per volume when estimating totals. Do not claim every logical byte is reclaimable.

Store aggregates and candidate records; avoid retaining a permanent index of every private filename unless the user opts in. Keep full scan indexes bounded or ephemeral.

## 7. Application inventory and leftover intelligence

Windows has no universal list of every file owned by every desktop application. Leftover detection must aggregate multiple independent sources rather than rely on a folder's name or absence from Installed Apps.

Inventory evidence:
- Uninstall registry entries in HKLM/HKCU, 32-bit and 64-bit registry views.
- MSI inventory using appropriate read-only installer APIs; do not query Win32_Product.
- MSIX/AppX package registrations and provisioned/shared package evidence where permitted.
- Known install locations, executable metadata, package identifiers, publisher, product codes.
- Start menu shortcuts and registered applications as supporting evidence only.
- Running processes, relevant services, scheduled task references and shared runtime indicators where accessible.
- Historical local snapshots recording known application presence and later absence.
- Curated per-app ownership rules, exact known locations and version compatibility.

Potential locations: per-user Local, LocalLow and Roaming AppData; ProgramData and eligible install paths for analysis only unless an exact approved rule exists.

Classification:
1. Installed app cache: known cache-only path for a currently installed app.
2. Confirmed historical leftover: previously observed installation, exact matching artifact and current absence across relevant inventories.
3. Likely leftover: known application-specific artifact with supporting evidence but no reliable previous inventory.
4. Ambiguous/shared artifact: protected or analysis-only.

Never automatically remove an entire AppData folder, uninstall directory, unknown publisher folder, shared library, configuration database, user profile, saved project, license key or account/session data just because the app disappears.

Require multiple evidence signals; preserve portable apps, multiple versions, other-user installs, shared vendor components, partially removed apps, enterprise installations and app data intentionally kept for reinstall. First-run detection is less reliable than historical detection. Leftovers are unselected by default and individually reviewed, including confirmed historical leftovers in v1.

## 8. Rule catalog architecture

Use declarative, curated and versioned cleanup rules rather than broad extension matching.

Each rule contains:
- rule_id, name, version, category, owner identity, compatible OS/app versions.
- base known-folder ID, narrow relative path/pattern, recursive scope, allowed attributes/types.
- minimum age (if justified), required ownership evidence, process/installation conditions.
- explicit exclusions, protected subpaths, maximum scope, action type.
- risk level, rationale, expected impact, restore support, privilege requirement.
- source/reference, test fixtures, enabled flag.

Rules may identify candidates, not grant deletion authority. The compiled native protection policy always wins. Reject traversal, absolute paths, alternate data streams, uncontrolled wildcards, scripts, shell commands and arbitrary executable actions in rule files. Validate schemas, path containment, uniqueness and supported versions. Ship bundled rules first; later support signed, versioned catalog updates, rollback protection, staged releases and a kill switch. An update cannot expand native protected boundaries.

## 9. Cleanup taxonomy

### Safe Clean (default)
Only explicitly verified disposable files under narrow allowlisted roots, subject to age, ownership, state and protection checks:
- Stale user temporary files under a conservative policy.
- Known app cache subdirectories, thumbnails and regenerable GPU/web caches when supported and idle.
- Diskzoo's own disposable cache.
- Carefully defined application-generated temporary artifacts.
Default initial temp age: at least 7 days since last modification, configurable only within safe rule limits. Age is a filter, never enough on its own.

### Recommended Clean (review first)
- Supported browser cache, not browser profiles, credentials, history, extensions, passwords, cookies or session data.
- Known development download caches such as package-manager cache directories, when the tool documents regeneration and user consents to future downloads.
- Old application logs and crash diagnostics only when known and explained.
- Selected cleanup candidates that may require app closure or re-download.
- Eligible system cleanup implemented through supported Windows facilities after explicit consent.

### Advanced Review
- Uninstalled application remnants, large personal files and duplicates.
- Old installers/downloads, archives, virtual machines, developer builds, game assets, unused empty folders.
- Recycle Bin emptying, Windows-managed rollback/cleanup options if later supported.
Never preselect personal/unknown files. Use a separate confirmation and reversible action where supported.

### Protected / excluded
- Windows, WinSxS, System32, DriverStore, Windows Installer cache, servicing files, boot/recovery partitions, EFI, System Volume Information.
- Program Files/WindowsApps contents, shared runtimes, package databases, Windows Defender files.
- Registry hives, pagefile.sys, hiberfil.sys, swap files, VSS snapshots.
- Profile roots, Documents/Desktop/Pictures/Videos/Music/Downloads, browser user data, email stores, credentials, wallets, SSH keys, certificates, app settings, saved work and source repositories.
- Other users' files, inaccessible data, sync roots/placeholders, mounted disks, aliases, protected system/reparse objects, Diskzoo database/journal/quarantine.
- Unknown ownership, unsupported filesystem operations, files in use, active update/install workflows.

Personal locations can be shown in read-only large-file/duplicate analysis if requested, but are never automated cleanup targets. Explicit user-selected personal files may be sent to the Recycle Bin through a separate guarded manual flow; core protection cannot be overridden. Do not delete empty directories unless explicitly reviewed or a tested cache rule owns the directory.

## 10. Safety intelligence engine

Use hard policy gates before risk/confidence scoring. A confidence score helps explain candidates, not bypass protections.

Hard gates:
1. Candidate originated from a recognized scan and valid rule or approved manual-review class.
2. Scope is local, supported, and authorized for current user.
3. Stable volume/file identity matches the scanned identity.
4. Every ancestor and the final path are validated; no link/reparse traversal or root escape.
5. Exclusions, protected paths, sensitive attributes, membership of shared/sync areas and ownership conflicts checked.
6. File is not changing, held incompatibly, required by active processes or blocked by running installer/update policy.
7. Operation is compatible with supported filesystem and explicit user confirmation.
8. Quarantine or Recycle Bin action verified as supported; no silent permanent-delete fallback.
9. Revalidate rule version, per-file metadata and scope immediately before mutation.
10. On missing evidence, access denial, stale plan, unexpected state or verification failure, skip and explain.

Risk levels:
- Safe: specific disposable artifact, verified ownership, conservative conditions.
- Recommended: known regenerable artifact with an impact such as cache rebuild.
- Advanced: potentially useful or uncertain data requiring explicit selection.
- Blocked: protected, ambiguous, inaccessible or incompatible; no action.

Use independent confidence labels (high/medium/low) for ownership evidence. A high ownership score does not make personal data disposable.

File-in-use detection is best effort: use file-sharing semantics and supported process checks as evidence, never promise every active file can be detected. Do not terminate processes, force unlock, alter attributes/ACLs, use ownership takeover, or schedule deletion at reboot.

## 11. Cleanup transaction and recovery

Flow:
Scan -> classify -> review -> create plan -> preflight -> authorize -> execute item-by-item -> reconcile -> report.

Plan contains opaque plan/candidate IDs, scan ID, rule/policy versions, selected actions, snapshot identities, expected sizes, risk reasons, expiry and approval state. Native backend owns and seals it. Expire stale plans, reject replay, revalidate changed files. Serialize mutation per volume and prevent concurrent conflicting operations.

Windows-specific execution:
- Use handle-based Win32 inspection (CreateFileW, GetFileInformationByHandleEx) and native handle-bound rename/delete operations when supported.
- Opening the final component with FILE_FLAG_OPEN_REPARSE_POINT alone does NOT secure intermediate ancestors. Anchor/validate the directory chain, hold suitable handles where possible, constrain sharing/rename behavior, and verify identities. If the implementation cannot guarantee containment for an operation, refuse it.
- Avoid path-only delete after a path check (TOCTOU race). Do not directly use recursive remove_dir_all on arbitrary scan results.
- Validate physical identity, link count, reparse/attribute state, permitted final path, parent chain, size/timestamp and supported operation under handles at execution time.
- Do not delete hard-linked or otherwise ambiguous files in automatic cleanup.
- Journal intent before mutation and actual completion afterward. Per-item results are idempotently reconciled on restart; no claim that a bulk filesystem cleanup is atomic.
- If using Shell Recycle Bin operations, constrain supported cases, revalidate the target, report per-item outcomes and refuse unsafe/racy situations.
- Locked, changed, disappeared, denied, unsupported and failed items are separately reported; cancellation stops new operations and reconciles current operations.

Deletion methods:
A. Same-volume quarantine: eligible files moved into a restricted, app-owned directory using safe rename; preserve file identity and metadata where supported. Does NOT immediately increase free disk space.
B. Windows Recycle Bin: guarded manual removal using supported Shell APIs; consumes space until actually emptied.
C. Verified permanent deletion: only eligible disposable files under strict policy and explicit confirmation (can be default action for safe cache after user approves plan); irreversible.
D. Windows-managed operation: fixed supported OS action, separate review and elevation, never direct file deletion.

Quarantine stores original identity/path, volume, reason, timestamps, metadata, rule and retention state. Default suggested retention: 7 days, with a size cap; expiration/purge must be opt-in and accurately explained. On full quarantine, do not silently switch to permanent deletion. Reject restoration over existing files; offer skip or a user-approved alternate safe location. Revalidate restored parent chains and enforce ACL/data confidentiality; do not restore into protected paths or through links. No recovery promise for permanent deletion or OS-managed cleanup. If a cross-volume copy/verify workflow is not implemented and tested, refuse cross-volume recovery or quarantine.

Display: estimated reclaimable bytes, bytes removed from original location, bytes retained in quarantine/Recycle Bin, actual free-space change and skipped/failed counts separately. Actual free-space change can be affected by concurrent system activity.

## 12. Windows system cleanup and optimization

Use supported Windows UI or documented maintenance operations instead of manipulating system-owned folders. Keep system tasks out of the automatic cache cleaner.
- Recycle Bin: use Windows Shell facilities; emptying is permanent and requires confirmation.
- Storage Sense and Temporary Files: offer clear links/guidance when direct supported integration is unavailable.
- Windows component store: optional documented component cleanup, invoked through a fixed, narrowly scoped Windows maintenance action only after consent; preserve standard Windows protections. Never directly delete WinSxS or use ResetBase by default.
- Driver/installer/update data: report or delegate to Windows; do not remove manually.
- Disk optimization: show supported Optimize Drives functionality; let Windows decide media-appropriate optimization (e.g., TRIM/retrim vs HDD optimization). No arbitrary frequent defrag.
- Storage health: report available health indicators, temperature, capacity and media type where supported; USB/RAID/NVMe limitations and unknown results are shown honestly. Do not label health "good" if unavailable.
- No forced reboots, update-service changes or deletion of diagnostic data during active troubleshooting.

## 13. Storage analyzer and duplicate finder

Storage analyzer:
- Interactive drive selector, usage donut, treemap, folder tree, sortable table, categories and breadcrumbs.
- Top N folders/files, size/date/type filters, search, reveal in Explorer, details and export.
- Virtualize large lists and paginate backend queries. Limit chart node count.
- Include inaccessible/unclassified space and clear distinction between logical and allocated bytes.
- Only scan file contents on demand for duplicate verification; do not display private previews by default.

Duplicates:
1. Group files by equal logical size; ignore zero-byte and excluded targets by default.
2. Distinguish hard links (same physical file) from actual duplicates.
3. Optionally compute sampled hashes to reduce work; never treat a partial hash as proof.
4. Stream full BLAKE3 hashes for remaining candidates, with bounded buffers.
5. Byte-compare candidates for destructive operations and revalidate file identity/content before action.
6. Display groups, paths, metadata, source drives and potential savings.
7. Suggest a keeper (e.g., user-preferred location); never auto-delete, guarantee at least one verified copy remains, respect manually protected keepers.
8. Skip cloud placeholders, sensitive system files, active or changed files and unsupported cases.
9. For personal files default to a manual Recycle Bin flow with no permanent fallback.

## 14. Data model (SQLite)

Tables and key fields:
- settings: key, value, updated_at.
- volumes: volume_id, filesystem, label, capacity, capabilities, last_seen.
- scans: scan_id, kind, scope, status, started_at, finished_at, counts, rule_version.
- inventory_snapshots: snapshot_id, captured_at, scope, completeness.
- applications: app_id, identity_type, publisher, product_code/package_family, install_scope, observed state.
- application_observations: snapshot_id, app_id, evidence type, confidence, observed_at.
- rules: rule_id, version, category, enabled, provenance, schema version.
- candidates: candidate_id, scan_id, volume_id, file_id, path, size, allocation estimate, metadata, rule_id, classification, risk, evidence, action eligibility.
- cleanup_plans: plan_id, scan_id, policy_version, plan_digest, state, expiry, authorized_at.
- cleanup_items: plan_id, candidate_id, action, state, actual outcome, error_code.
- operation_journal: operation_id, item_id, intent, state, timestamps, observed filesystem state.
- quarantine_entries: entry_id, original path, location/identity, metadata, size, expiry, status.
- exclusions: exclusion_id, volume/root, scope, kind, created_at.
- duplicate_groups/members: group identity, scan_id, hash, keeper flag, file identity.
- schedules: schedule_id, policy, triggers, enabled (later).
- history: event_id, job_id, summary, observed free-space delta, timestamp.

Schema versioning, transactions for journal/state, indexes on scan and state, foreign keys, bounded retention and crash-safe migration. Use a restricted per-user data directory. No storing file contents or secrets in logs/database; paths may be sensitive, so keep them local, bound retention and offer history removal/export with a privacy warning. Do not place the SQLite DB on network shares. Keep journal/recovery data separate from deletable history.

## 15. IPC and privilege boundaries

Example restricted commands:
get_dashboard, list_volumes, start_scan, cancel_job, get_job_status,
get_scan_results, get_storage_tree, get_large_files, get_duplicate_groups,
get_app_inventory, get_candidate_details, create_cleanup_plan, preview_plan,
authorize_plan, execute_plan, get_history, get_quarantine, restore_entry,
purge_quarantine, update_exclusions, get_settings, set_settings.

Mutating commands accept opaque IDs and typed actions, not arbitrary paths, shell strings or delete flags. Backend validates all DTOs, limits batch size and binds operation to a live approved plan. User-selected roots go through native picker and validation. Use per-window Tauri capabilities, explicit permissions for custom commands, strict CSP, bundled local UI, no remote scripts, no unrestricted filesystem/shell plugin exposure, and no privileged exposed devtools in production.

Run UI and core as standard user by default. For a later elevated operation:
- Use a separately signed, narrow helper launched only after a clear consent/UAC event.
- Authenticate caller/session, use ACL-protected local IPC and a fresh, one-time scoped authorization.
- Independently verify plan, native policy, target identity, allowed operation and caller identity inside helper. Never trust the UI's classification or generic path.
- No generic elevated delete, shell or command execution endpoint. Use an allowlist of fixed operations.
- Use protected install location and validate binary integrity; exit when the approved task is complete.
- Do not elevate scanning unnecessarily or install an always-running privileged service.

If secure elevation has not been implemented and audited, defer privileged operations to Windows UI.

## 16. UI and experience

Design direction: premium Windows Fluent-inspired desktop UI with an original modern, minimal design; restrained accent, subtle elevation, rounded corners, high contrast, clear visual hierarchy and smooth, purposeful motion. Light/dark/system modes, keyboard navigation, accessible labels, screen-reader support, reduced motion and DPI scaling.

Sidebar:
- Overview
- Smart Clean
- Deep Clean
- App Leftovers
- Storage Analyzer
- Large Files
- Duplicates
- Disk Health (when supported)
- Quarantine
- Activity
- Settings

Overview:
- Main drive usage and free space, category visual, quick scan button.
- Scan status, recommended recoverable estimate, last successful cleanup.
- Show skipped/protected items without frightening the user.

Cleanup flow:
- Scan stage: progress, location/category, elapsed time, cancel.
- Review stage: expandable categories, app owner, count, estimated bytes, reason and consequences; Safe items alone may be preselected, never deleted before approval.
- Plan review: action, permanence, estimated actual recovery, items skipped, user selections.
- Execution: progress, per-item summaries, cancel.
- Result: actual free-space difference, removed/quarantined bytes, partial failures, restore eligibility and history link.

App leftovers: app name/publisher, evidence confidence, installed/absent/ambiguous state, path, file type and controls to exclude/review.
Analyzer: breadcrumbs, tree map, directory table, filter/search; no destructive action in scan views without a separate guarded review.
Quarantine: retention, volume, space held, original locations, restore and permanently purge confirmations.
Settings: theme, scan scope, age thresholds within defined safety bounds, exclusions, optional updates/schedule, log retention and privacy controls.

Do not use misleading health scores, urgency, fake threats, forced upgrades, or unnecessary animation.

## 17. Scheduling, concurrency and reliability

- Initial release is manual-first. Later add opt-in scheduled Safe Clean only, using Windows Task Scheduler under the current user and pre-authorized narrow policies.
- Schedule default to off; support idle/low-space triggers, user-defined intervals, battery and activity constraints, and skip if update/install activity is known.
- Never schedule leftover, duplicate or personal-file deletion, Recycle Bin emptying, privileged OS tasks or permanent quarantine purges without separate explicit policy/consent.
- Single-instance application and conflicting-job coordination; serialize mutations, use per-volume job locks and process-safe guards.
- Worker events include job_id, sequence, phase, processed counts/bytes and status. Throttle progress updates; frontend requests pages of results.
- No fake progress percentages when total is unknown.
- On cancellation, close handles safely and leave journal consistent; do not promise instant cancellation during a blocking native operation.
- On crash/restart, reconcile interrupted items without automatically resuming deletions. Require a fresh scan/approval if necessary.
- Disk-full checks, bounded logs, SQLite integrity checks and backup of critical metadata. If durable journaling is unavailable, stop cleanup.
- No OS changes on app launch; uninstall stops schedules and offers a conscious quarantine decision rather than purging it silently.

## 18. Mandatory edge-case behavior

- Junction/symlink/reparse/mount loop or swapped ancestor: skip; no traversal or out-of-scope deletion.
- NTFS hard links, alternate data streams, compressed/sparse files: account conservatively; skip unsupported mutations.
- Path aliases, case-sensitive directories, DOS device syntax, UNC paths, long Unicode, reserved names: canonicalize using trusted handles; reject ambiguous/device/stream paths.
- Cloud sync, Files On-Demand, network paths, encrypted/EFS files, removable media: do not hydrate or auto-delete; unsupported cases remain analysis-only.
- Drive-letter reassignment, disconnect, unmount, BitLocker lock: verify stable volume identity and abort affected work.
- Current user lacks permission, different SID, changed ownership or ACL: skip, no permission takeover.
- File open, changing, recently recreated, moved/replaced after scan, or other process race: revalidate and skip.
- Active app, installer, Windows servicing or reboot pending: defer affected category.
- Multiple versions, portable apps, shared vendor folders, absent/incomplete inventory: ambiguous, no automatic leftover deletion.
- Empty folders, zero-byte files, hidden/system attributes and new files: no automatic action based only on these facts.
- Same physical duplicate, keeper missing/changed: no deletion.
- Full quarantine/disk, failed moves/copies, restore conflict, missing source volume: stop, journal and show recovery options; never overwrite.
- Low-memory, millions of files, large files, slow HDD, cancellation: bounded queues, streaming scan/hash, partial results and responsive UI.
- Power loss, crash, DB corruption, failed update or interrupted privileged helper: reconcile safely; disable mutation until state is trusted.
- Corrupt/malicious rule bundle, stale rule or forged IPC: reject; native protections cannot be overridden.
- False scan estimates or concurrent unrelated free-space changes: distinguish estimated from observed results.

## 19. Testing and security validation

Build in disposable Windows VMs with snapshots and synthetic test roots. Do not develop destructive tests against a real user's profile.

- Unit: classifiers, protection policy, paths, rule parser, plan states, accounting and duplicate grouping.
- Property/fuzz: invalid paths/Unicode, crafted rules, exclusions, stale IDs, malformed IPC and journal transitions.
- Integration: NTFS handles, links/junctions created or swapped at every stage, hard links, sharing violations, races, cloud placeholder behavior, file IDs, ACLs, long paths, sparse/compressed files.
- VM matrix: supported Windows builds, standard/admin users, SSD/HDD simulation, NTFS; unsupported filesystems and removable/network targets remain safe. Test DPI, themes and offline mode.
- Failure injection: process crash, power loss simulation, DB/disk full, cancellation during operations, restore conflict, failed signing/update.
- App rules: fixture-based positives and negatives per supported application and version; protect credentials/config/projects. Test actual apps in VMs before enabling rules.
- Performance: 100k/1m+ synthetic entries, bounded memory, cancellation latency, UI responsiveness and hash throughput.
- Security: threat model (malicious filesystem content, WebView compromise, untrusted catalog, elevated confused deputy), code review concentrated in small native mutation surface, dependency audit, SBOM, signature tests and privilege abuse tests.
- Release gate: no out-of-scope mutation in adversarial tests; all default candidates pass rule/protection tests; every action produces auditable outcome; no automatic personal data removal; interrupted operations reconcile.

Document residual risks; no test suite proves safety for every Windows configuration.

## 20. Development roadmap

Phase 0 — Foundation and threat model:
Set up Cargo/pnpm/Tauri workspace, CI, UI tokens, test VMs, safety invariants, DTOs and persistence migrations.

Phase 1 — Read-only core:
Implement volume discovery, native safe scanning, job controls, storage dashboard, folder tree, large-file finder and aggregate sizing. No deletion functionality.

Phase 2 — Classification and preview:
Build app inventory, rule engine, hard protection policy, candidate evidence, review UI and sealed cleanup plans. Start with a small curated rule set and fixture tests.

Phase 3 — Safe cleanup MVP:
Implement handle-bound revalidation/executor, journal, per-item outcomes, optional tested quarantine and restore. Add safe-temp/cache rules incrementally. Test adversarial filesystem races before release.

Phase 4 — Leftovers and deeper storage:
Historical inventory, leftover review, browser/dev cache adapters, duplicate finder, guided manual Recycle Bin actions and storage visualizations. Expand rules only with validated evidence.

Phase 5 — Polish and distribution:
Accessibility, localization-ready strings, performance tuning, signing, signed updater, installer/uninstaller recovery behavior, privacy/security documentation, beta in disposable VMs and opt-in real-world feedback.

Phase 6 — Advanced operations:
Only after stable core: scheduler, low-space notices, tray, health indicators, supported Windows optimization, administrator helper, signed catalog updates and ARM64 evaluation.

Each phase ships only after safety tests pass. Avoid promising a calendar estimate until team capacity, rule support and Windows compatibility are decided.

## 21. Performance, release and acceptance targets

Engineering targets, not measured guarantees:
- Lightweight installer: aim below 20 MB excluding WebView2 runtime and optional assets.
- Idle total process-tree RAM: aim near/below 100 MB where practical; benchmark WebView2 included.
- Startup: aim under 2 seconds on a reference modern SSD machine.
- Responsive UI during scan, bounded memory, predictable disk I/O and cancellable jobs.
- Offline-first: core functionality available without internet.
- No account creation, telemetry or service dependency in v1; optional update checks clearly controlled.
- Signed release artifacts and update signatures; stage rollout, verify hashes/signatures, protect signing keys and maintain recovery procedures.
- No installer behavior that performs cleanup or adds a privileged service without consent.

Acceptance criteria:
- Scans are read-only, actionable items have evidence and reason, protected files cannot be selected.
- User approves a plan; any changed or unsafe item is skipped rather than force-deleted.
- Cleanup displays accurate success/failure/skipped counts and separates removed bytes from truly reclaimed space.
- Verified quarantine restores without silently overwriting data; permanent cleanup is explicitly irreversible.
- Clean cancellation, restart recovery, supported Windows version matrix and adversarial filesystem tests pass.
- The UI remains usable under heavy scans, with accessible controls and no misleading promises.

## 22. Product decisions and reference documentation

Proposed defaults (confirm before release): Diskzoo working name, Windows 11 x64 first, no server/account, manual-first cleaning, 7-day initial temp age, 7-day optional quarantine retention, current-user scope and curated bundled rules. Domain, trademark and app-store name availability have not been verified. The architecture is a blueprint, not implemented or benchmarked software.

Official technical references:
- Tauri capabilities: https://v2.tauri.app/security/capabilities/
- Tauri permissions: https://v2.tauri.app/security/permissions/
- Tauri signed updater: https://v2.tauri.app/plugin/updater/
- Microsoft CreateFileW: https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew
- Microsoft reparse points: https://learn.microsoft.com/en-us/windows/win32/fileio/reparse-points
- Microsoft package inventory: https://learn.microsoft.com/en-us/powershell/module/appx/get-appxpackage
- Microsoft component cleanup: https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder?view=windows-11
- Microsoft component store size: https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/determine-the-actual-size-of-the-winsxs-folder?view=windows-11

Product philosophy: Maximum storage recovery. Minimum system risk. Complete user control.
