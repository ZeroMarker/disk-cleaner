use crate::util::{timed_output, timeout};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use cap_std::fs::Dir;
use colored::Colorize;

use crate::display::format_size;
use crate::safety::{has_symlink_parent, is_safe_cache_path};
use crate::scan::{JunkFile, dir_size, gradle_homes, is_junk};
use crate::tools;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CleanCommandResult {
    Success,
    Unavailable,
    Failed,
}

impl JunkFile {
    fn verify_target(&self, parent: &Dir, relative: &Path) -> Result<()> {
        self.identity
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing scan identity"))?
            .verify(parent, relative)
    }
}

fn command_available(cmd: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        #[cfg(windows)]
        {
            [".exe", ".com", ".bat", ".cmd"]
                .iter()
                .any(|ext| dir.join(format!("{cmd}{ext}")).is_file())
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let candidate = dir.join(cmd);
            candidate
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        }
    })
}

fn run_clean_cmd(tool: &str, dry_run: bool) -> Result<CleanCommandResult> {
    let Some((cmd, args)) = tools::clean_cmd(tool) else {
        return Ok(CleanCommandResult::Unavailable);
    };
    if dry_run {
        if !command_available(cmd) {
            println!("  {} command unavailable: {cmd}", "[dry-run]".yellow());
            return Ok(CleanCommandResult::Unavailable);
        }
        println!("  {} {} {}", "[dry-run]".yellow(), cmd, args.join(" "));
        return Ok(CleanCommandResult::Success);
    }
    // Output is captured, so a prompt would be invisible; give commands no
    // stdin so one that asks for confirmation fails instead of hanging.
    let output = match timed_output(cmd, args, timeout("DCLEAN_CLEAN_TIMEOUT_SECS", 300)?) {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("  {} command not found: {cmd}", "skipped".yellow());
            return Ok(CleanCommandResult::Unavailable);
        }
        Err(error) => return Err(error.into()),
    };
    if output.status.success() {
        for stream in [&output.stdout, &output.stderr] {
            for line in String::from_utf8_lossy(stream).lines() {
                println!("  {}", line.dimmed());
            }
        }
        Ok(CleanCommandResult::Success)
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        println!(
            "  {} {} {} ({})",
            "failed".red(),
            cmd,
            args.join(" "),
            err.trim()
        );
        Ok(CleanCommandResult::Failed)
    }
}

pub(crate) fn clean_cache(
    junk: &[JunkFile],
    dry_run: bool,
    cache_parents: &HashMap<PathBuf, Dir>,
) -> Result<()> {
    for item in junk {
        let Some(tool) = item.tool.as_deref() else {
            anyhow::bail!("cache item has no tool identity: {}", item.path.display());
        };
        if !is_safe_cache_path(tool, &item.path) {
            anyhow::bail!(
                "unsafe or changed {tool} cache path: {}",
                item.path.display()
            );
        }
    }

    let mut cleaned = 0u64;
    let mut planned = 0u64;
    let mut had_failure = false;
    let mut cmd_cleaned = HashSet::new();
    for item in junk {
        let tool = item.tool.as_deref().expect("cache items were validated");
        if tools::clean_cmd(tool).is_some() {
            if cmd_cleaned.insert(tool.to_string()) {
                match run_clean_cmd(tool, dry_run)? {
                    CleanCommandResult::Success => {
                        if dry_run {
                            planned += junk
                                .iter()
                                .filter(|entry| entry.tool.as_deref() == Some(tool))
                                .map(|entry| entry.size)
                                .sum::<u64>();
                        } else {
                            match reclaimed_by_command(junk, tool) {
                                Ok(bytes) => cleaned += bytes,
                                Err(error) => {
                                    had_failure = true;
                                    eprintln!(
                                        "  {} cannot measure {} after cleanup: {error}",
                                        "warning".yellow(),
                                        tool
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    CleanCommandResult::Failed => {
                        had_failure = true;
                        println!(
                            "  {} {} cache after command failure",
                            "skipped".yellow(),
                            tool
                        );
                        continue;
                    }
                    CleanCommandResult::Unavailable => {
                        had_failure = true;
                        continue;
                    }
                }
            } else {
                continue;
            }
        }
        if dry_run {
            planned += item.size;
            println!(
                "  {} remove directory recursively: {}",
                "[dry-run]".yellow(),
                item.path.display()
            );
        } else {
            if !is_safe_cache_path(tool, &item.path) {
                had_failure = true;
                println!(
                    "  {} unsafe or changed path: {}",
                    "skipped".yellow(),
                    item.path.display()
                );
                continue;
            }
            let res = cache_parents
                .get(&item.path)
                .zip(item.path.file_name())
                .ok_or_else(|| anyhow::anyhow!("missing validated parent: {}", item.path.display()))
                .and_then(|(parent, name)| {
                    anyhow::ensure!(
                        crate::safety::points_to_open_dir(item.path.parent().unwrap(), parent)?,
                        "cache parent changed"
                    );
                    item.verify_target(parent, Path::new(name))?;
                    Ok(parent.remove_dir_all(name)?)
                });
            match res {
                Ok(_) => {
                    cleaned += item.size;
                    println!("  {} {}", "removed".green(), item.path.display());
                }
                Err(e) => {
                    had_failure = true;
                    println!("  {} {} ({})", "failed".red(), item.path.display(), e);
                }
            }
        }
    }

    if dry_run {
        println!(
            "\n{} Dry run complete. Approximately {} of matched content would be removed. Native commands may clean a different amount.",
            "Done!".bold().cyan(),
            format_size(planned).yellow()
        );
    } else {
        println!(
            "\n{} Approximately {} of matched content removed. Free disk space was not measured.",
            "Done!".bold().green(),
            format_size(cleaned).yellow()
        );
    }
    if had_failure {
        anyhow::bail!("one or more cache cleanup items failed or were skipped");
    }
    Ok(())
}

fn reclaimed_by_command(junk: &[JunkFile], tool: &str) -> Result<u64> {
    junk.iter()
        .filter(|item| item.tool.as_deref() == Some(tool))
        .map(|item| {
            let remaining = match std::fs::symlink_metadata(&item.path) {
                Ok(meta) if meta.is_dir() => dir_size(&item.path)?,
                Ok(_) => anyhow::bail!("cache no longer a directory"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                Err(e) => return Err(e.into()),
            };
            Ok(item.size.saturating_sub(remaining))
        })
        .sum()
}

pub(crate) fn clean_items(
    junk: &[JunkFile],
    dry_run: bool,
    include_files: bool,
    root: &Dir,
    scan_path: &Path,
) -> Result<()> {
    let homes = gradle_homes()?;
    let absolute_root = scan_path.canonicalize()?;
    let mut cleaned = 0u64;
    let mut had_failure = false;
    for item in junk {
        if dry_run {
            println!("  {} {}", "[dry-run]".yellow(), item.path.display());
        } else {
            let relative = match item.path.strip_prefix(scan_path) {
                Ok(relative) if !relative.as_os_str().is_empty() => relative,
                _ => {
                    had_failure = true;
                    println!(
                        "  {} outside scan root: {}",
                        "skipped".yellow(),
                        item.path.display()
                    );
                    continue;
                }
            };
            if !matches!(has_symlink_parent(root, relative), Ok(false)) {
                had_failure = true;
                println!(
                    "  {} changed parent path: {}",
                    "skipped".yellow(),
                    item.path.display()
                );
                continue;
            }
            let metadata = match root.symlink_metadata(relative) {
                Ok(metadata) => metadata,
                Err(error) => {
                    had_failure = true;
                    println!(
                        "  {} {} ({})",
                        "skipped".yellow(),
                        item.path.display(),
                        error
                    );
                    continue;
                }
            };
            if metadata.file_type().is_symlink() {
                had_failure = true;
                println!("  {} symlink: {}", "skipped".yellow(), item.path.display());
                continue;
            }
            // Re-derive the junk category from the live metadata; a path
            // whose meaning changed since the scan is skipped.
            if is_junk(
                &item.path,
                metadata.is_dir(),
                metadata.is_file(),
                include_files,
            ) != Some(item.category.as_str())
            {
                had_failure = true;
                println!(
                    "  {} changed path: {}",
                    "skipped".yellow(),
                    item.path.display()
                );
                continue;
            }
            let absolute = absolute_root.join(relative);
            if homes
                .iter()
                .any(|h| absolute.starts_with(h) || h.starts_with(&absolute))
                || item.verify_target(root, relative).is_err()
            {
                had_failure = true;
                eprintln!(
                    "  {} protected or changed target: {}",
                    "skipped".yellow(),
                    item.path.display()
                );
                continue;
            }
            let res = if metadata.is_dir() {
                root.remove_dir_all(relative)
            } else {
                root.remove_file(relative)
            };
            match res {
                Ok(_) => {
                    cleaned += item.size;
                    println!("  {} {}", "removed".green(), item.path.display());
                }
                Err(e) => {
                    had_failure = true;
                    println!("  {} {} ({})", "failed".red(), item.path.display(), e);
                }
            }
        }
    }

    if dry_run {
        println!(
            "\n{} Dry run complete. Approximately {} of matched content would be removed.",
            "Done!".bold().cyan(),
            format_size(junk.iter().map(|j| j.size).sum::<u64>()).yellow()
        );
    } else {
        println!(
            "\n{} Removed approximately {} of matched content.",
            "Done!".bold().green(),
            format_size(cleaned).yellow()
        );
    }
    if had_failure {
        anyhow::bail!("one or more cleanup items failed or were skipped");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::is_safe_cache_path;
    use crate::scan::scan_directory;
    use cap_std::ambient_authority;
    use std::fs;

    #[test]
    fn command_reclaim_uses_post_cleanup_size() {
        let root =
            std::env::temp_dir().join(format!("disk-cleaner-reclaim-test-{}", std::process::id()));
        let cache = root.join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("remaining.bin"), vec![0u8; 25]).unwrap();
        let junk = vec![JunkFile {
            identity: None,
            path: cache,
            size: 100,
            category: "renamed cache label".into(),
            tool: Some("npm".into()),
        }];

        assert_eq!(reclaimed_by_command(&junk, "npm").unwrap(), 75);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_cleanup_target_is_reported_as_failure() {
        let missing = std::env::temp_dir().join(format!(
            "disk-cleaner-missing-clean-test-{}",
            std::process::id()
        ));
        let junk = vec![JunkFile {
            identity: None,
            path: missing,
            size: 1,
            category: "system".into(),
            tool: None,
        }];
        let root = Dir::open_ambient_dir(std::env::temp_dir(), ambient_authority()).unwrap();
        assert!(clean_items(&junk, false, false, &root, &std::env::temp_dir()).is_err());
    }

    #[test]
    fn clean_reports_partial_failure_after_removing_valid_item() {
        let root =
            std::env::temp_dir().join(format!("disk-cleaner-partial-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let removable = root.join("remove.log");
        fs::write(&removable, b"remove").unwrap();
        let result = scan_directory(root.to_str().unwrap(), true).unwrap();
        let mut items = result.items;
        items.push(JunkFile {
            identity: None,
            path: root.join("missing.log"),
            size: 1,
            category: "temp/log".into(),
            tool: None,
        });
        let opened = Dir::open_ambient_dir(&root, ambient_authority()).unwrap();

        assert!(clean_items(&items, false, true, &opened, &root).is_err());
        assert!(!removable.exists());
        // Windows cannot remove a directory while a handle to it is open.
        drop(opened);
        fs::remove_dir(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn changed_scan_parent_cannot_redirect_deletion_outside_root() {
        use std::os::unix::fs::symlink;

        let base =
            std::env::temp_dir().join(format!("disk-cleaner-parent-test-{}", std::process::id()));
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(root.join("project")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("project/notes.log"), b"original").unwrap();
        fs::write(outside.join("notes.log"), b"keep").unwrap();
        let opened = Dir::open_ambient_dir(&root, ambient_authority()).unwrap();
        let items = scan_directory(root.to_str().unwrap(), true).unwrap().items;
        fs::rename(root.join("project"), root.join("project-old")).unwrap();
        symlink(&outside, root.join("project")).unwrap();

        assert!(clean_items(&items, false, true, &opened, &root).is_err());
        assert_eq!(fs::read(outside.join("notes.log")).unwrap(), b"keep");
        assert!(root.join("project-old/notes.log").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn cache_item_without_tool_identity_is_rejected_before_deletion() {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "disk-cleaner-cache-identity-test-{}",
            std::process::id()
        ));
        let cache = root.join("cache");
        let registry = root.join("registry");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&registry).unwrap();
        let marker = cache.join("keep.bin");
        let registry_marker = registry.join("keep.bin");
        fs::write(&marker, b"keep").unwrap();
        fs::write(&registry_marker, b"keep").unwrap();
        assert!(is_safe_cache_path("npm", &cache));
        assert!(!is_safe_cache_path("unknown", &cache));

        let junk = vec![
            JunkFile {
                identity: None,
                path: registry,
                size: 4,
                category: "cargo cache".into(),
                tool: Some("cargo".into()),
            },
            JunkFile {
                identity: None,
                path: cache,
                size: 4,
                category: "npm cache".into(),
                tool: None,
            },
        ];
        assert!(clean_cache(&junk, false, &HashMap::new()).is_err());
        assert!(marker.exists());
        assert!(registry_marker.exists());

        fs::remove_dir_all(root).unwrap();
    }
}
