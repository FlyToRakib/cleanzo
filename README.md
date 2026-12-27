# Cleanzo

A small, fast, offline storage cleaner for Windows that puts safety first.

- **Smart Clean** removes old temporary files and rebuildable system caches.
- **Deep Clean** covers browser, app and developer caches, with the effect of each explained.
- **App Leftovers** finds folders that removed apps left behind and shows the evidence.
- **Storage Analyzer, Large Files and Duplicates** show where your space went.
- **Saved scans** open your last Storage Analyzer result right away and show what grew since.
- **Quarantine** lets you restore what you moved there.

No account, no tracking, no registry cleaning and no health scores.

## How it protects your files

- Scanning only reads. Nothing changes until you approve a plan, and each plan runs once.
- The interface can never name a file to delete. It can only point at items from a scan.
- Right before each change, Cleanzo locks the parent folders, opens the file, and checks that it
  is still the same file. Anything open, changed, linked or protected is skipped.
- Windows, Program Files, other users, passwords, keys and code repositories are off limits.
  No setting or cleanup rule can override that.
- Files you pick yourself go to the Recycle Bin. App leftovers go to quarantine.

## What it stores

Everything stays on your PC, in `%LOCALAPPDATA%\com.flytorakib.cleanzo`: settings, the activity
list, quarantine, and the last Storage Analyzer scan of up to 12 drives or folders. Saved scans hold
file and folder names. You can turn them off and delete them in Settings.

See [SECURITY.md](SECURITY.md) for the threat model and known limits, and [docs/PLAN.md](docs/PLAN.md)
for the design.

## Requirements

Windows 11 x64. It is also expected to work on Windows 10 22H2, which is not tested yet. Cleaning needs NTFS.
Drives with FAT or exFAT can be measured but not cleaned, because they have no file IDs to verify.

## Build

You need Rust, Node 22, pnpm and the Visual Studio C++ build tools.

```powershell
pnpm install
pnpm dev      # run the app
pnpm dev:ui   # interface only, in a browser, with sample data
pnpm build    # installer in target/release/bundle/nsis
```

## Test

```powershell
cargo test --workspace
pnpm check
pnpm test
```

The tests that really delete files run on GitHub's disposable machines. They are behind the
`sandbox-tests` feature, so a normal test run on your PC does not include them.
