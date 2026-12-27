# Security and safety

## Reporting

Please report problems privately through **Security > Report a vulnerability** on GitHub. Any way
to make Cleanzo change a file it should not is a security problem.

## Threat model

| Threat | Defence |
|---|---|
| A link swapped in after the scan | Every parent folder is opened without following links and held so it cannot be renamed. The file's real path and ID are checked through the same handle that deletes it. |
| A file replaced or edited after the scan | Volume, file ID, size and modified time must all match. |
| A compromised interface | Commands accept opaque IDs only. Plans are sealed, expire, and run once. No file, shell or network access is granted to the web view. |
| A bad cleanup rule | Rules only suggest. They cannot use absolute paths, parent folders or commands, and the compiled policy requires a known cache folder. |
| Crash or power loss | Intent is saved before each change. On start, open records are settled; nothing resumes by itself. |
| A damaged journal | Cleaning turns off until the user chooses Repair. Repair keeps the damaged file and takes settings, exclusions and quarantined items back from their own copies. |
| A damaged or outdated saved scan | It is checked by hash and ignored if damaged. Files picked from it are verified again, like any other. |
| A file the Recycle Bin cannot hold | The deletion is refused before it starts, and the result is confirmed. |

Cleanzo runs as a normal user. It never asks for administrator rights, ends programs, takes
ownership or changes permissions.

## Known limits

- "In use" is judged by whether Windows lets Cleanzo open the file alone. A program that closed a
  file but still expects it cannot be detected. Idle time and app checks reduce this risk.
- The Recycle Bin works by path, not by handle. Cleanzo pins the parent folders and confirms the
  result, but there is a brief moment after its own check when the Windows Shell opens the file.
- Permanent deletion is not secure erasure.
- Builds are not code-signed yet, so Windows SmartScreen may warn. Compare the SHA-256 checksum.
- No test suite proves safety on every PC. Keep backups.

## Adding a cleanup rule

Edit `rules/builtin/catalog.json`. A rule needs a source that says the data can be rebuilt. It must
also pass `cargo test -p cleanzo-rules`, which checks every rule against the compiled policy.
