use std::fs;
use std::path::Path;

use anyhow::Result;
use cap_std::fs::Dir;
use same_file::Handle;

use crate::tools;
use crate::util::home_dir;

// Avoid retaining one open descriptor per match on Unix. Change time also
// detects rapid inode reuse. Unlinking a sibling hard link changes ctime.
#[cfg(unix)]
#[derive(PartialEq)]
pub(crate) struct TargetId(u64, u64, Option<(i64, i64)>);

#[cfg(windows)]
pub(crate) struct TargetId(Handle);

impl TargetId {
    pub(crate) fn capture(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        {
            let meta = cap_std::fs::Metadata::from_just_metadata(fs::symlink_metadata(path)?);
            Ok(Self::from_meta(&meta))
        }
        #[cfg(windows)]
        {
            Ok(Self(Handle::from_path(path)?))
        }
    }

    #[cfg(unix)]
    fn from_meta(meta: &cap_std::fs::Metadata) -> Self {
        use cap_std::fs::MetadataExt;
        Self(
            meta.dev(),
            meta.ino(),
            (meta.is_dir() || meta.nlink() == 1).then(|| (meta.ctime(), meta.ctime_nsec())),
        )
    }

    pub(crate) fn verify(&self, parent: &Dir, relative: &Path) -> Result<()> {
        let meta = parent.symlink_metadata(relative)?;
        anyhow::ensure!(!meta.file_type().is_symlink(), "target became a symlink");
        #[cfg(unix)]
        let same = {
            let current = Self::from_meta(&meta);
            self.0 == current.0 && self.1 == current.1 && (self.2.is_none() || self.2 == current.2)
        };
        #[cfg(windows)]
        let same = {
            let file = if meta.is_dir() {
                parent.open_dir(relative)?.into_std_file()
            } else {
                parent.open(relative)?.into_std()
            };
            self.0 == Handle::from_file(file)?
        };
        anyhow::ensure!(same, "target changed since scan");
        Ok(())
    }
}

pub(crate) fn points_to_open_dir(path: &Path, dir: &Dir) -> Result<bool> {
    let opened = Handle::from_file(dir.try_clone()?.into_std_file())?;
    Ok(opened == Handle::from_path(path)?)
}

pub(crate) fn has_symlink_parent(root: &Dir, relative: &Path) -> Result<bool> {
    for parent in relative.parent().into_iter().flat_map(Path::ancestors) {
        if !parent.as_os_str().is_empty() && root.symlink_metadata(parent)?.file_type().is_symlink()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_protected_path(path: &Path) -> bool {
    let protected = [
        Path::new("/"),
        Path::new("/bin"),
        Path::new("/boot"),
        Path::new("/dev"),
        Path::new("/etc"),
        Path::new("/home"),
        Path::new("/lib"),
        Path::new("/lib64"),
        Path::new("/opt"),
        Path::new("/proc"),
        Path::new("/root"),
        Path::new("/run"),
        Path::new("/sbin"),
        Path::new("/srv"),
        Path::new("/sys"),
        Path::new("/tmp"),
        Path::new("/usr"),
        Path::new("/var"),
    ];
    protected.contains(&path)
}

/// A cache path is safe to act on only when it is absolute, not a protected
/// system directory, free of symlink/`..` components, an existing directory,
/// of the shape expected for that tool after canonicalization, at the exact
/// configured location (for directory-deletion tools), and either below the
/// home directory or nested at least four components deep.
pub(crate) fn is_safe_cache_path(tool: &str, path: &Path) -> bool {
    if !tools::is_supported_tool(tool)
        || !path.is_absolute()
        || is_protected_path(path)
        || !tools::is_expected_manual_cache_path(tool, path)
    {
        return false;
    }

    // Compare the resolved target with the expected cache shape, and reject
    // symlinks in every component. This also accepts Windows paths whose
    // canonical form has an extended-length prefix.
    if path.ancestors().any(|part| {
        fs::symlink_metadata(part)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(true)
    }) || path
        .components()
        .any(|component| component == std::path::Component::ParentDir)
    {
        return false;
    }

    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        return false;
    }

    let Ok(canonical) = path.canonicalize() else {
        return false;
    };
    if is_protected_path(&canonical) || !tools::has_expected_cache_shape(tool, &canonical) {
        return false;
    }

    // A cache directory must be below the user profile or nested sufficiently
    // deeply in the filesystem. The expected-shape check above still applies.
    let home = home_dir().canonicalize().ok();
    home.as_ref()
        .is_some_and(|home| canonical.starts_with(home) && canonical != *home)
        || canonical.components().count() >= 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn manual_cache_path_requires_configured_location() {
        let unexpected = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join("app/repository");
        assert!(!tools::is_expected_manual_cache_path("maven", &unexpected));
        assert!(!tools::is_expected_manual_cache_path(
            "vcpkg",
            &unexpected.with_file_name("downloads")
        ));
    }

    #[test]
    fn rejects_protected_and_mismatched_cache_paths() {
        assert!(!is_safe_cache_path("npm", Path::new("/")));
        assert!(!is_safe_cache_path("npm", &home_dir()));
        assert!(!tools::has_expected_cache_shape(
            "unknown",
            Path::new("/tmp/cache")
        ));
        assert!(!tools::has_expected_cache_shape(
            "winget",
            Path::new("/Users/test/AppData/Local/Microsoft/WinGet/Packages")
        ));
        assert!(tools::has_expected_cache_shape(
            "winget",
            Path::new("/Users/test/AppData/Local/Temp/WinGet")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn moved_scan_root_is_detected() {
        use cap_std::ambient_authority;

        let base = std::env::temp_dir().join(format!(
            "disk-cleaner-root-change-test-{}",
            std::process::id()
        ));
        let root = base.join("root");
        let moved = base.join("moved");
        fs::create_dir_all(&root).unwrap();
        let opened = Dir::open_ambient_dir(&root, ambient_authority()).unwrap();
        fs::rename(&root, &moved).unwrap();
        fs::create_dir(&root).unwrap();

        assert!(!points_to_open_dir(&root, &opened).unwrap());
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cache_path_with_symlinked_parent_is_rejected() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("disk-cleaner-symlink-test-{}", std::process::id()));
        let real = root.join("real");
        fs::create_dir_all(real.join("cache")).unwrap();
        symlink(&real, root.join("alias")).unwrap();

        assert!(is_safe_cache_path("npm", &real.join("cache")));
        assert!(!is_safe_cache_path("npm", &root.join("alias/cache")));

        fs::remove_dir_all(root).unwrap();
    }
}
