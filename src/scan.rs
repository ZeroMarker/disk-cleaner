use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use cap_std::fs::Dir;
use colored::Colorize;
use walkdir::WalkDir;

use crate::safety::TargetId;
use crate::util::{env_path, home_dir_opt};

pub(crate) struct JunkFile {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) identity: Option<TargetId>,
    pub(crate) category: String,
    pub(crate) tool: Option<String>,
}

pub(crate) struct ScanResult {
    pub(crate) items: Vec<JunkFile>,
    pub(crate) skipped: usize,
    pub(crate) cache_parents: HashMap<PathBuf, Dir>,
}

pub(crate) fn is_junk(
    path: &Path,
    is_dir: bool,
    is_file: bool,
    include_files: bool,
) -> Option<&'static str> {
    let name = path.file_name().and_then(|name| name.to_str())?;

    // WalkDir supplies the file type without another metadata lookup. It does
    // not follow symlinks, so links cannot become cleanup targets.
    if is_dir {
        match name {
            "node_modules" | "__pycache__" | ".pytest_cache" | ".mypy_cache" => {
                return Some("cache/build");
            }
            // The user-level Gradle home holds wrapper distributions and
            // configuration, so only project-level .gradle directories match.
            ".gradle" if !is_home_dir(path.parent()) => return Some("cache/build"),
            "target"
                if path
                    .parent()
                    .is_some_and(|parent| parent.join("Cargo.toml").is_file()) =>
            {
                return Some("cache/build");
            }
            _ => {}
        }
    }

    if !is_file {
        return None;
    }

    match name {
        ".DS_Store" | "Thumbs.db" | "desktop.ini" => Some("system"),
        _ if include_files
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("tmp" | "temp" | "swp" | "swo" | "bak" | "log")
            ) =>
        {
            Some("temp/log")
        }
        _ => None,
    }
}

fn is_home_dir(path: Option<&Path>) -> bool {
    let (Some(path), Some(home)) = (path, home_dir_opt()) else {
        return false;
    };
    match (path.canonicalize(), home.canonicalize()) {
        (Ok(path), Ok(home)) => path == home,
        _ => false,
    }
}

pub(crate) fn dir_size(path: &Path) -> Result<u64> {
    let mut size = 0;
    // Hard-linked files (common in pnpm and npm stores) share storage, so
    // count each inode once.
    #[cfg(unix)]
    let mut seen = std::collections::HashSet::new();
    for entry in WalkDir::new(path) {
        let entry = entry?;
        if entry.file_type().is_file() {
            let metadata = entry.metadata()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.nlink() > 1 && !seen.insert((metadata.dev(), metadata.ino())) {
                    continue;
                }
            }
            size += metadata.len();
        }
    }
    Ok(size)
}

// Protect the entire Gradle user home, including custom locations. A
// recursively deleted ancestor must not contain one of these directories.
pub(crate) fn gradle_homes() -> Result<Vec<PathBuf>> {
    let mut homes = Vec::new();
    for path in [
        home_dir_opt().map(|h| h.join(".gradle")),
        env_path("GRADLE_USER_HOME"),
    ]
    .into_iter()
    .flatten()
    {
        match path.canonicalize() {
            Ok(home) => homes.push(home),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(homes)
}

pub(crate) fn scan_directory(dir: &str, include_files: bool) -> Result<ScanResult> {
    let mut junk = Vec::new();
    let mut skipped = 0;
    let homes = gradle_homes()?;
    let root = Path::new(dir).canonicalize()?;
    let mut entries = WalkDir::new(dir).into_iter();
    while let Some(entry) = entries.next() {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == 0 => return Err(error.into()),
            Err(error) => {
                skipped += 1;
                eprintln!("  {} inaccessible path: {}", "skipped".yellow(), error);
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let absolute = root.join(entry.path().strip_prefix(dir)?);
        if homes.iter().any(|home| absolute.starts_with(home)) {
            if entry.file_type().is_dir() {
                entries.skip_current_dir();
            }
            continue;
        }
        let category = is_junk(
            entry.path(),
            entry.file_type().is_dir(),
            entry.file_type().is_file(),
            include_files,
        );
        if let Some(category) = category {
            if homes.iter().any(|home| home.starts_with(&absolute)) {
                continue;
            }
            let identity = Some(TargetId::capture(entry.path())?);
            let size = if entry.file_type().is_dir() {
                dir_size(entry.path())
            } else {
                entry
                    .metadata()
                    .map(|metadata| metadata.len())
                    .map_err(Into::into)
            };
            let size = match size {
                Ok(size) => size,
                Err(error) => {
                    skipped += 1;
                    eprintln!(
                        "  {} cannot size {}: {error}",
                        "skipped".yellow(),
                        entry.path().display()
                    );
                    if entry.file_type().is_dir() {
                        entries.skip_current_dir();
                    }
                    continue;
                }
            };
            junk.push(JunkFile {
                path: entry.path().to_path_buf(),
                size,
                identity,
                category: category.into(),
                tool: None,
            });

            // A matched directory is one cleanup item. Do not traverse its
            // contents, otherwise every nested file is reported as a second
            // item and later deletion attempts fail after the parent is gone.
            if entry.file_type().is_dir() {
                entries.skip_current_dir();
            }
        }
    }
    junk.sort_by_key(|item| std::cmp::Reverse(item.size));
    Ok(ScanResult {
        items: junk,
        skipped,
        cache_parents: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn unreadable_size_is_an_error() {
        let missing = std::env::temp_dir().join(format!(
            "disk-cleaner-missing-size-test-{}",
            std::process::id()
        ));
        assert!(dir_size(&missing).is_err());
    }

    #[test]
    fn scan_aggregates_and_skips_contents_of_junk_directories() {
        let root =
            std::env::temp_dir().join(format!("disk-cleaner-scan-test-{}", std::process::id()));
        let target = root.join("target");
        fs::create_dir_all(target.join("debug")).unwrap();
        fs::write(root.join("Cargo.toml"), b"[package]\nname = \"fixture\"\n").unwrap();
        fs::write(target.join("debug/artifact.bin"), vec![0u8; 128]).unwrap();
        fs::write(root.join("notes.log"), vec![0u8; 7]).unwrap();

        let results = scan_directory(root.to_str().unwrap(), true).unwrap();
        assert_eq!(results.skipped, 0);
        assert_eq!(results.items.len(), 2);
        assert_eq!(
            results
                .items
                .iter()
                .find(|item| item.path == target)
                .map(|item| item.size),
            Some(128)
        );
        assert!(
            !results
                .items
                .iter()
                .any(|item| item.path.ends_with("artifact.bin"))
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_gradle_dir_matches_but_home_gradle_does_not() {
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("disk-cleaner-gradle-test-{}", std::process::id()));
        fs::create_dir_all(base.join(".gradle")).unwrap();
        // HOME is not set on Windows; use the same lookup as the program.
        let home = home_dir_opt().unwrap();

        assert_eq!(
            is_junk(&base.join(".gradle"), true, false, false),
            Some("cache/build")
        );
        assert_eq!(is_junk(&home.join(".gradle"), true, false, false), None);

        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn hard_linked_files_are_counted_once() {
        let root =
            std::env::temp_dir().join(format!("disk-cleaner-hardlink-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.bin"), vec![0u8; 100]).unwrap();
        fs::hard_link(root.join("a.bin"), root.join("b.bin")).unwrap();

        assert_eq!(dir_size(&root).unwrap(), 100);

        fs::remove_dir_all(root).unwrap();
    }
}
