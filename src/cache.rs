use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use colored::Colorize;

use crate::safety::{TargetId, is_safe_cache_path, points_to_open_dir};
use crate::scan::{JunkFile, ScanResult, dir_size};
use crate::tools;

/// Scan results for one tool. Warnings are collected so that output order stays
/// deterministic when tools are scanned on separate threads.
#[derive(Default)]
struct ToolScan {
    items: Vec<JunkFile>,
    skipped: usize,
    cache_parents: HashMap<PathBuf, Dir>,
    warnings: Vec<String>,
    notes: Vec<String>,
}

fn is_permission_denied(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        let io = cause.downcast_ref::<std::io::Error>().or_else(|| {
            cause
                .downcast_ref::<walkdir::Error>()
                .and_then(walkdir::Error::io_error)
        });
        io.is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
    })
}

fn scan_tool(tool: &str, explicit: bool) -> ToolScan {
    let mut scan = ToolScan::default();
    let candidates = match tools::get_cache_dirs(tool) {
        Ok(dirs) => dirs,
        Err(error) => {
            scan.skipped += 1;
            scan.warnings
                .push(format!("cannot locate {tool} cache: {error}"));
            return scan;
        }
    };
    for (dir, category) in candidates {
        if let Err(error) = std::fs::symlink_metadata(&dir) {
            match error.kind() {
                std::io::ErrorKind::NotFound => (),
                std::io::ErrorKind::PermissionDenied
                    if !explicit && tools::is_system_tool(tool) =>
                {
                    scan.notes.push(format!(
                        "{} needs root; run 'sudo dclean cache --tool {tool}' to include it",
                        dir.display()
                    ));
                }
                _ => {
                    scan.skipped += 1;
                    scan.warnings
                        .push(format!("cannot inspect {}: {error}", dir.display()));
                }
            }
            continue;
        }
        if !is_safe_cache_path(tool, &dir) {
            scan.skipped += 1;
            scan.warnings.push(format!(
                "unsafe or unexpected {tool} path: {}",
                dir.display()
            ));
            continue;
        }
        let parent = if tools::clean_cmd(tool).is_none() {
            let Some(parent_path) = dir.parent() else {
                scan.skipped += 1;
                continue;
            };
            match Dir::open_ambient_dir(parent_path, ambient_authority()) {
                Ok(parent)
                    if points_to_open_dir(parent_path, &parent).unwrap_or(false)
                        && is_safe_cache_path(tool, &dir) =>
                {
                    Some(parent)
                }
                _ => {
                    scan.skipped += 1;
                    scan.warnings
                        .push(format!("changed cache parent: {}", parent_path.display()));
                    continue;
                }
            }
        } else {
            None
        };
        let identity = match parent.as_ref().map(|_| TargetId::capture(&dir)).transpose() {
            Ok(id) => id,
            Err(error) => {
                scan.skipped += 1;
                scan.warnings
                    .push(format!("cannot identify {}: {error}", dir.display()));
                continue;
            }
        };
        let size = match dir_size(&dir) {
            Ok(size) => size,
            Err(error)
                if !explicit && tools::is_system_tool(tool) && is_permission_denied(&error) =>
            {
                scan.notes.push(format!(
                    "{} needs root; run 'sudo dclean cache --tool {tool}' to include it",
                    dir.display()
                ));
                continue;
            }
            Err(error) => {
                scan.skipped += 1;
                scan.warnings
                    .push(format!("cannot size {}: {error}", dir.display()));
                continue;
            }
        };
        if size > 0 {
            if let Some(parent) = parent {
                scan.cache_parents.insert(dir.clone(), parent);
            }
            scan.items.push(JunkFile {
                path: dir,
                identity,
                size,
                category,
                tool: Some(tool.to_string()),
            });
        }
    }
    scan
}

pub(crate) fn scan_cache(tools_list: &[String], explicit: bool) -> Result<ScanResult> {
    // Tool lookups spawn subprocesses and size large directories, so scan the
    // tools concurrently and merge in the original order.
    let scans: Vec<ToolScan> = std::thread::scope(|scope| {
        let handles: Vec<_> = tools_list
            .iter()
            .map(|tool| scope.spawn(move || scan_tool(tool, explicit)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("cache scan thread panicked"))
            .collect()
    });

    let mut junk = Vec::new();
    let mut skipped = 0;
    let mut cache_parents = HashMap::new();
    for scan in scans {
        for warning in &scan.warnings {
            eprintln!("  {} {warning}", "skipped".yellow());
        }
        for note in &scan.notes {
            eprintln!("  {} {note}", "not included".dimmed());
        }
        skipped += scan.skipped;
        junk.extend(scan.items);
        cache_parents.extend(scan.cache_parents);
    }
    junk.sort_by_key(|item| std::cmp::Reverse(item.size));
    Ok(ScanResult {
        items: junk,
        skipped,
        cache_parents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn unreadable_directory_is_reported_as_permission_denied() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!(
            "disk-cleaner-permission-test-{}",
            std::process::id()
        ));
        let locked = root.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("file"), b"data").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = dir_size(&root);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&root).unwrap();

        // root can read the directory regardless of its mode.
        if let Err(error) = result {
            assert!(is_permission_denied(&error));
        }
        assert!(!is_permission_denied(&anyhow::anyhow!("other failure")));
    }
}
