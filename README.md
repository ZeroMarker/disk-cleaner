# disk-cleaner

A fast disk cleanup tool written in Rust.

## Features

- Scan directories for known build caches and system files; optionally include temporary, swap, backup, and log files
- Clean detected caches for 29 package managers and development tools
- Use native cleanup commands (e.g. `npm cache clean`, `pip cache purge`) where defined; an unavailable or failed command does not trigger directory deletion
- Dry-run mode to preview before deleting
- Colorful terminal output
- Cross-platform support (Linux, macOS, Windows)

## Install

```bash
cargo install dclean

# Or from a local checkout (installs both binary names)
cargo install --path .
```

## Usage

The binary is installed under both names, `disk-cleaner` and the short alias `dclean`; they are the same program. Examples below use `dclean`.

### Directory Cleanup

```bash
# Preview the current directory (running with no arguments does this)
dclean

# Preview a specific path
dclean clean --path /home/user --dry-run

# Preview temporary, swap, backup, and log files as well
dclean clean --path /home/user --include-files --dry-run

# Clean junk files with confirmation
dclean clean --path /home/user
```

The scan root itself is never a deletion target. Directory cleanup protects both `~/.gradle` and `GRADLE_USER_HOME`, including their contents. Before direct deletion, dclean checks the scanned target's identity again. Avoid modifying scanned trees during cleanup. The check and deletion are separate operations.

### Cache Cleanup

```bash
# Scan all tool caches
dclean cache --dry-run

# Review all supported tool caches and confirm cleanup
dclean cache

# Clean specific tool
dclean cache --tool npm
dclean cache --tool cargo --dry-run
```

Cache path queries have a 10-second timeout per command. Native cleanup commands have a 300-second timeout each. Override these with `DCLEAN_LOOKUP_TIMEOUT_SECS` and `DCLEAN_CLEAN_TIMEOUT_SECS` (positive integer seconds). A timeout stops the direct child process and returns an error. Descendants may continue running and changes already made by the tool are not rolled back.

## Supported Tools

Cache cleanup uses native commands where defined. Directory deletion is used only for tools without a native command. If a command is unavailable or fails, dclean reports an error and skips directory deletion for that tool.

`cache --dry-run` checks whether native commands are available and shows the action planned for each detected cache. A missing command is marked as skipped; it is never replaced with directory deletion. The dry run remains read-only but exits with an error when a detected cache cannot be safely cleaned. A native command may clean other caches managed by that tool beyond the paths shown in the scan, and may leave some matched content in place.

| Category | Tools | Cleanup Method |
|----------|-------|----------------|
| **Node.js** | npm, pnpm, yarn, bun | native command |
| **Node.js** | deno | native command |
| **Python** | pip, poetry, conda, pdm, uv | native command |
| **Rust** | cargo | directory |
| **Go** | go | native command (`go clean`) |
| **Ruby** | gem | directory |
| **PHP** | composer | native command |
| **Java** | maven | directory |
| **Gradle** | gradle | directory |
| **Elixir** | hex | directory |
| **Dart/Flutter** | pub | native command |
| **.NET** | nuget | native command |
| **C/C++** | vcpkg | directory |
| **System** | apt, dnf, zypper, brew | native command |
| **System** | pacman, snap, winget | directory |
| **Runtime** | mise | native command |
| **Logs** | journalctl (explicit `--tool journalctl` only) | native command |

`journalctl` vacuums system logs rather than a cache, so it is skipped by `cache` without `--tool` and must be requested with `--tool journalctl`. System caches owned by root (apt, snap, pacman, dnf, zypper) that the current user cannot read are listed as not included in the default scan instead of cancelling it; clean them with, for example, `sudo dclean cache --tool apt`. When a tool is named with `--tool`, an unreadable cache still cancels cleanup. Native commands run without standard input, so a command that asks for confirmation fails rather than waiting. `cache` also requires `HOME` (or `USERPROFILE`) to be set. `pnpm` honours `XDG_DATA_HOME` and `bun` honours `BUN_INSTALL`.

Docker and Flatpak are not supported by `cache`; use their own tools for manual cleanup.

## Detected Junk (Directory Scan)

| Category     | Examples                                  |
|-------------|-------------------------------------------|
| cache/build | `node_modules`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.gradle` (project directories only; `~/.gradle` is never matched), Rust `target` beside `Cargo.toml` |
| system      | `.DS_Store`, `Thumbs.db`, `desktop.ini`   |
| temp/log (opt-in) | `*.tmp`, `*.bak`, `*.log`, `*.swp`        |

`build`, `dist`, `.cache`, `.npm`, and `.yarn` directories are not automatically classified as junk by directory scanning. `clean --dry-run` (and the no-argument preview) shows every full path before confirmation. If any path cannot be inspected or sized, the scan exits with an error and cleanup does not start.

## Safety and size estimates

Both `--dry-run` modes (and the no-argument preview) do not delete files. `clean` and `cache` show the targets and require `y` to proceed; pressing Enter or any other key cancels. An incomplete scan or an unsafe cache path cancels cleanup. Changed targets that fail revalidation are skipped and the command exits nonzero. Earlier successful deletions are not rolled back.

Directory cleanup and direct cache deletion use paths relative to directories opened during the scan. A replaced scan root or symlinked parent is rejected before directory cleanup. Directly deleted caches must match the tool's configured full path; cache paths containing symlinks are rejected. Native cleanup commands may affect caches outside the listed paths, so review the command shown by `cache --dry-run` before confirming.

All sizes are estimates based on file lengths (hard-linked files are counted once on Unix), not measured free disk space. For direct deletion, the result uses the size measured before cleanup. For native commands, it uses the decrease in size of matched paths after the command; the command may clean more or less elsewhere.

## Scan Benchmark

On Linux or macOS, run the benchmark from the repository root:

```bash
scripts/benchmark-scan.sh 10000
```

The script builds a release binary, creates a temporary tree with the requested number of ordinary files and one tenth as many files inside a matched `node_modules` directory, times one scan, and removes the tree. Use the same count on both revisions when comparing performance. Timing is excluded from CI because it depends on the machine and filesystem.

## License

MIT
