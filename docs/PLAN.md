# Cleanzo development plan

Goal: a small, fast, offline Windows storage cleaner whose first property is that it cannot
delete the wrong thing. Safety outranks recovered space, which outranks speed.

## Safety invariants

Every phase must keep these true. Each one has tests.

1. Scanning is read-only. Scanner crates contain no mutation calls.
2. The UI never sends a path to delete. It sends opaque IDs from a live scan.
3. Every mutation goes through one function, which re-checks everything at that moment.
4. Compiled protection rules beat rule files, user settings and UI input.
5. A target is opened, identified and removed through the same handle, while every parent
   folder is held open so it cannot be swapped for a link.
6. Changed, open, linked, protected or unverifiable items are skipped, never forced.
7. Personal files can only go to the Recycle Bin, and only when picked by hand.
8. App leftovers can only go to quarantine, and are never preselected.
9. Intent is journalled before the disk is touched. If the journal fails, cleaning stops.
10. Development and tests only ever mutate files they created inside a sandbox folder. A
    `confine` root in the policy enforces this below every other check.

11. A saved scan is only a list to look at. Removing a file from it passes the same checks as a
    fresh scan, so a file that changed since then is skipped. Cleaning never uses saved scans.
12. Quarantine describes itself: each batch carries a manifest, so a lost or damaged database
    never strands a quarantined file.

## Architecture

```
React UI -> typed Tauri commands (opaque IDs) -> engine (jobs, sessions, sealed plans)
   scanner / rules / inventory / duplicates : read-only discovery
   safety                                   : compiled policy, always wins
   cleanup                                  : the only crate that mutates
   persistence                              : SQLite journal, quarantine, history
   platform                                 : all Win32 and COM code
```

## Phases

| Phase | Deliverable | Exit gate |
|---|---|---|
| 0 Foundation | Workspace, DTOs, Win32 layer, CI skeleton | Builds, lint clean |
| 1 Read-only core | Volumes, parallel scanner, folder tree, large files | Accounting and link tests |
| 2 Classification | Rule catalog, protection policy, sealed plans | Hostile rule and path tests |
| 3 Safe cleanup | Handle-bound executor, journal, quarantine, restore | Race, lock and link tests |
| 4 Leftovers and duplicates | App inventory, leftovers, duplicates, Recycle Bin | Keeper and evidence tests |
| 5 Desktop app | All screens, themes, accessibility | UI tests, visual review |
| 6 Distribution | Installer, checksums, CI build, install smoke test | Green CI, app launches |
| 7 Real-machine check | Read-only scans on real disks; cleanup in sandbox only | No real file changed |

## Saved scans

One file per drive or folder under `scans`, at most 12: a header, then compressed data with a hash.
A damaged or older file is ignored and the user scans again. A stopped scan never replaces a complete
one. A new scan is compared with the last one, folder by folder, to show growth.

## Deliberately later

The blueprint places these after a stable core: scheduler, tray mode, elevated helper, remote
rule updates, ARM64. Code signing and the signed updater need a certificate and keys that only
the owner can supply.
