use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "disk-cleaner-cli-test-{}-{}",
            std::process::id(),
            NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn clean_preview_shows_every_full_path_before_cleanup() {
    let root = TestDir::new();
    let long_name = format!("{}.log", "long-name-".repeat(8));
    for index in 0..50 {
        fs::write(root.0.join(format!("item-{index:02}.log")), b"junk").unwrap();
    }
    fs::write(root.0.join(&long_name), b"junk").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args([
            "clean",
            "--path",
            root.0.to_str().unwrap(),
            "--include-files",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let preview = stdout.split("  [dry-run]").next().unwrap();
    assert_eq!(preview.matches(".log").count(), 51);
    assert!(preview.contains(&root.0.join(long_name).display().to_string()));
}

#[test]
fn confirmed_clean_removes_only_listed_junk() {
    use std::io::Write;

    let root = TestDir::new();
    let junk = root.0.join("notes.log");
    let keep = root.0.join("notes.txt");
    fs::write(&junk, b"remove").unwrap();
    fs::write(&keep, b"keep").unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args([
            "clean",
            "--path",
            root.0.to_str().unwrap(),
            "--include-files",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    assert!(child.wait().unwrap().success());
    assert!(!junk.exists());
    assert!(keep.exists());
}

#[test]
fn preview_ignores_generic_build_and_dist_directories() {
    let root = TestDir::new();
    for name in ["build", "dist", "target", ".cache", ".npm"] {
        fs::create_dir(root.0.join(name)).unwrap();
        fs::write(root.0.join(name).join("data.bin"), b"keep").unwrap();
    }
    fs::write(root.0.join("notes.log"), b"keep").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["clean", "--path", root.0.to_str().unwrap(), "--dry-run"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Nothing to clean.")
    );
}

#[test]
fn transient_files_require_explicit_opt_in() {
    let root = TestDir::new();
    fs::write(root.0.join("notes.log"), b"keep").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["clean", "--path", root.0.to_str().unwrap(), "--dry-run"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Nothing to clean.")
    );

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args([
            "clean",
            "--path",
            root.0.to_str().unwrap(),
            "--include-files",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("notes.log")
    );
}

#[cfg(unix)]
#[test]
fn preview_does_not_follow_symlinked_junk() {
    use std::os::unix::fs::symlink;

    let root = TestDir::new();
    let outside = TestDir::new();
    fs::create_dir(outside.0.join("dependencies")).unwrap();
    fs::write(outside.0.join("notes.log"), b"keep").unwrap();
    symlink(outside.0.join("dependencies"), root.0.join("node_modules")).unwrap();
    symlink(outside.0.join("notes.log"), root.0.join("notes.log")).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args([
            "clean",
            "--path",
            root.0.to_str().unwrap(),
            "--include-files",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Nothing to clean.")
    );
}

#[test]
fn no_arguments_previews_current_directory_without_deleting() {
    let root = TestDir::new();
    let junk = root.0.join(".DS_Store");
    fs::write(&junk, b"junk").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .current_dir(&root.0)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains(".DS_Store"));
    assert!(junk.exists(), "default preview must not delete anything");
}

#[test]
fn short_alias_binary_previews_current_directory() {
    let root = TestDir::new();
    let junk = root.0.join(".DS_Store");
    fs::write(&junk, b"junk").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_dclean"))
        .current_dir(&root.0)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains(".DS_Store")
    );
    assert!(junk.exists(), "default preview must not delete anything");
}

#[test]
fn scan_subcommand_no_longer_exists() {
    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["scan"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn configured_cache_directory_is_accepted() {
    let root = TestDir::new();
    let downloads = root.0.join("downloads");
    fs::create_dir(&downloads).unwrap();
    fs::write(downloads.join("archive.bin"), b"cache").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["cache", "--tool", "vcpkg", "--dry-run"])
        .env("VCPKG_ROOT", &root.0)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains(&downloads.display().to_string())
    );
}

#[test]
fn confirmed_cache_cleanup_removes_configured_directory() {
    use std::io::Write;

    let root = TestDir::new();
    let downloads = root.0.join("downloads");
    fs::create_dir(&downloads).unwrap();
    fs::write(downloads.join("archive.bin"), b"cache").unwrap();
    let keep = root.0.join("installed.bin");
    fs::write(&keep, b"keep").unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["cache", "--tool", "vcpkg"])
        .env("VCPKG_ROOT", &root.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    assert!(child.wait().unwrap().success());
    assert!(!downloads.exists());
    assert!(keep.exists());
}

#[cfg(unix)]
#[test]
fn missing_native_command_is_skipped_in_preview_and_cleanup() {
    use std::io::Write;

    let root = TestDir::new();
    let bin = root.0.join("bin");
    let cache = root.0.join("cache");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("keep.bin"), b"keep").unwrap();

    let preview = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["cache", "--tool", "npm", "--dry-run"])
        .env("NPM_CONFIG_CACHE", &cache)
        .env("PATH", &bin)
        .output()
        .unwrap();
    assert!(!preview.status.success());
    let stdout = String::from_utf8(preview.stdout).unwrap();
    assert!(stdout.contains("command unavailable: npm"));
    assert!(!stdout.contains("remove directory recursively"));
    assert!(stdout.contains("Approximately 0 B of matched content would be removed"));

    let mut child = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["cache", "--tool", "npm"])
        .env("NPM_CONFIG_CACHE", &cache)
        .env("PATH", &bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(cache.join("keep.bin").exists());
}

#[test]
fn manual_tools_have_explicit_error() {
    for tool in ["docker", "flatpak"] {
        let output = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
            .args(["cache", "--tool", tool, "--dry-run"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("requires manual cleanup")
        );
    }
}

#[cfg(unix)]
#[test]
fn failed_native_command_keeps_cache_directory() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let root = TestDir::new();
    let bin = root.0.join("bin");
    let cache = root.0.join("cache");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("keep.bin"), b"keep").unwrap();

    let npm = bin.join("npm");
    fs::write(&npm, "#!/bin/sh\nexit 9\n").unwrap();
    fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).unwrap();

    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut child = Command::new(env!("CARGO_BIN_EXE_disk-cleaner"))
        .args(["cache", "--tool", "npm"])
        .env("NPM_CONFIG_CACHE", &cache)
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    let output = child.wait_with_output().unwrap();

    assert!(!output.status.success());
    assert!(cache.join("keep.bin").exists());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("cache after command failure")
    );
}

#[test]
fn clean_protects_gradle_homes_and_their_ancestors() {
    use std::io::Write;
    let root = TestDir::new();
    let custom = root.0.join("node_modules/project/.gradle");
    let default = root.0.join(".gradle");
    for dir in [&custom, &default] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("keep.log"), b"keep").unwrap();
    }
    let project = root.0.join("project/.gradle");
    fs::create_dir_all(&project).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dclean"))
        .args(["clean", "--include-files"])
        .current_dir(&root.0)
        .env("HOME", &root.0)
        .env("GRADLE_USER_HOME", &custom)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(!project.exists());
    for dir in [custom, default] {
        assert!(dir.join("keep.log").exists());
    }
}

#[test]
fn scan_root_is_never_a_cleanup_candidate() {
    let root = TestDir::new();
    let dir = root.0.join("node_modules");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("keep"), b"keep").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dclean"))
        .args(["clean", "--dry-run", "--path"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Nothing to clean"));
}

#[cfg(unix)]
#[test]
fn replacement_after_confirmation_prompt_is_preserved() {
    use std::io::{Read, Write};
    for name in ["notes.log", "node_modules", "downloads"] {
        let root = TestDir::new();
        let target = root.0.join(name);
        let create = || {
            if name == "notes.log" {
                fs::write(&target, b"data").unwrap();
            } else {
                fs::create_dir(&target).unwrap();
                fs::write(target.join("data"), b"data").unwrap();
            }
        };
        create();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dclean"));
        if name == "downloads" {
            cmd.args(["cache", "--tool", "vcpkg"])
                .env("VCPKG_ROOT", &root.0);
        } else {
            cmd.args(["clean", "--include-files"]);
        }
        let mut child = cmd
            .current_dir(&root.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut preview = Vec::new();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        while !preview.ends_with(b"Proceed? [y/N] ") {
            let mut byte = [0];
            stdout.read_exact(&mut byte).unwrap();
            preview.push(byte[0]);
        }
        fs::rename(&target, root.0.join("old")).unwrap();
        create();
        child.stdin.take().unwrap().write_all(b"y\n").unwrap();
        assert!(!child.wait_with_output().unwrap().status.success());
        assert!(target.exists());
    }
}

#[cfg(unix)]
#[test]
fn inaccessible_cache_is_not_reported_as_missing() {
    use std::os::unix::fs::PermissionsExt;
    let root = TestDir::new();
    let locked = root.0.join("locked");
    fs::create_dir_all(locked.join("registry")).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = locked.join("registry").try_exists().is_err();
    let output = Command::new(env!("CARGO_BIN_EXE_dclean"))
        .args(["cache", "--tool", "cargo", "--dry-run"])
        .env("CARGO_HOME", &locked)
        .output()
        .unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    if denied {
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("cannot inspect"));
    }
}

#[cfg(unix)]
#[test]
fn timeout_cancels_lookup_and_native_cleanup_without_deleting_cache() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let root = TestDir::new();
    let npm = root.0.join("npm");
    fs::write(&npm, b"#!/bin/sh\nexec /bin/sleep 10\n").unwrap();
    fs::set_permissions(&npm, fs::Permissions::from_mode(0o755)).unwrap();
    let cache = root.0.join("cache");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("keep"), b"keep").unwrap();
    for lookup in [true, false] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dclean"));
        cmd.args(["cache", "--tool", "npm"])
            .env("PATH", &root.0)
            .env("DCLEAN_LOOKUP_TIMEOUT_SECS", "1")
            .env("DCLEAN_CLEAN_TIMEOUT_SECS", "1");
        if lookup {
            cmd.arg("--dry-run").env_remove("NPM_CONFIG_CACHE");
        } else {
            cmd.env("NPM_CONFIG_CACHE", &cache);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"y\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("timed out"));
        assert!(cache.join("keep").exists());
    }
}
