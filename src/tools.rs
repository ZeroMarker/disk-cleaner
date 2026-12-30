//! Table-driven registry of supported tools.
//!
//! Each entry bundles everything that used to live in separate `match`
//! tables: cache-directory resolution, the native cleanup command (if
//! any), the expected canonical path shape, the exact manual-deletion
//! paths (if any), and the system / explicit-only flags. Adding a tool
//! means adding one row here.

use std::path::{Path, PathBuf};

use crate::util::{command_path, env_path, home_dir, xdg_cache_dir};

type Candidates = anyhow::Result<Vec<(PathBuf, String)>>;

pub(crate) struct ToolSpec {
    pub(crate) name: &'static str,
    /// Native cleanup command; `None` means validated directory deletion.
    pub(crate) clean_cmd: Option<(&'static str, &'static [&'static str])>,
    /// Resolve candidate cache directories given the home directory.
    pub(crate) dirs: fn(&Path) -> Candidates,
    /// Expected shape of the canonicalized cache path.
    pub(crate) shape: fn(&Path) -> bool,
    /// Exact expected paths for directory-deletion tools; `None` for
    /// native-command tools (their paths are not deleted directly).
    pub(crate) manual_path: Option<fn(&Path, &Path) -> bool>,
    /// Cache normally readable only by root (apt, snap, ...).
    pub(crate) system: bool,
    /// Deletes data other than disposable caches; only run when named
    /// explicitly with `--tool`, never in the default all-tools scan.
    pub(crate) explicit_only: bool,
}

pub(crate) fn tool_spec(name: &str) -> Option<&'static ToolSpec> {
    TOOL_SPECS.iter().find(|spec| spec.name == name)
}

pub(crate) fn is_supported_tool(name: &str) -> bool {
    tool_spec(name).is_some()
}

pub(crate) fn supported_tool_names() -> Vec<&'static str> {
    TOOL_SPECS.iter().map(|spec| spec.name).collect()
}

/// Tools scanned by `cache` without `--tool`.
pub(crate) fn default_tool_names() -> Vec<String> {
    TOOL_SPECS
        .iter()
        .filter(|spec| !spec.explicit_only)
        .map(|spec| spec.name.to_string())
        .collect()
}

pub(crate) fn is_system_tool(name: &str) -> bool {
    tool_spec(name).is_some_and(|spec| spec.system)
}

pub(crate) fn clean_cmd(tool: &str) -> Option<(&'static str, &'static [&'static str])> {
    tool_spec(tool).and_then(|spec| spec.clean_cmd)
}

pub(crate) fn get_cache_dirs(tool: &str) -> Candidates {
    let home = home_dir();
    tool_spec(tool).map_or_else(|| Ok(Vec::new()), |spec| (spec.dirs)(&home))
}

pub(crate) fn has_expected_cache_shape(tool: &str, path: &Path) -> bool {
    tool_spec(tool).is_some_and(|spec| (spec.shape)(path))
}

pub(crate) fn is_expected_manual_cache_path(tool: &str, path: &Path) -> bool {
    // Native-command tools (and unknown names) have no exact-path rule;
    // the flag is only meaningful for directory-deletion tools.
    match tool_spec(tool).and_then(|spec| spec.manual_path) {
        Some(expected) => expected(path, &home_dir()),
        None => true,
    }
}

// ---------------------------------------------------------------------
// Cache-directory resolvers (one small function per tool)

fn candidate(path: PathBuf, label: &str) -> Candidates {
    Ok(vec![(path, label.into())])
}

fn configured_or_query(var: &str, cmd: &str, args: &[&str]) -> anyhow::Result<Option<PathBuf>> {
    match env_path(var) {
        Some(path) => Ok(Some(path)),
        None => command_path(cmd, args),
    }
}

fn dirs_uv(home: &Path) -> Candidates {
    let cache = configured_or_query("UV_CACHE_DIR", "uv", &["cache", "dir"])?
        .unwrap_or_else(|| xdg_cache_dir(home).join("uv"));
    candidate(cache, "uv cache")
}

fn dirs_npm(home: &Path) -> Candidates {
    let cache = configured_or_query("NPM_CONFIG_CACHE", "npm", &["config", "get", "cache"])?
        .unwrap_or_else(|| home.join(".npm"));
    candidate(cache, "npm cache")
}

fn dirs_cargo(home: &Path) -> Candidates {
    let cargo_home = env_path("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    let mut dirs = Vec::new();
    for (subdir, label) in [
        ("registry", "cargo crate source cache"),
        ("git", "cargo git source cache"),
    ] {
        let path = cargo_home.join(subdir);
        dirs.push((path, label.into()));
    }
    Ok(dirs)
}

fn dirs_journalctl(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/log/journal"), "journalctl")
}

fn dirs_apt(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/cache/apt/archives"), "apt archives")
}

fn dirs_snap(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/lib/snapd/cache"), "snap cache")
}

fn dirs_winget(_home: &Path) -> Candidates {
    // Packages contains installed portable applications, not disposable cache.
    let Some(local) = env_path("LOCALAPPDATA") else {
        return Ok(vec![]);
    };
    candidate(local.join("Temp").join("WinGet"), "winget cache")
}

fn dirs_mise(home: &Path) -> Candidates {
    let cache = env_path("MISE_CACHE_DIR").unwrap_or_else(|| xdg_cache_dir(home).join("mise"));
    candidate(cache, "mise cache")
}

fn dirs_brew(home: &Path) -> Candidates {
    let cache = command_path("brew", &["--cache"])?.unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            home.join("Library/Caches/Homebrew")
        } else {
            xdg_cache_dir(home).join("Homebrew")
        }
    });
    candidate(cache, "brew cache")
}

fn dirs_pip(home: &Path) -> Candidates {
    let cache = configured_or_query("PIP_CACHE_DIR", "pip", &["cache", "dir"])?
        .unwrap_or_else(|| xdg_cache_dir(home).join("pip"));
    candidate(cache, "pip cache")
}

fn dirs_poetry(home: &Path) -> Candidates {
    let cache =
        env_path("POETRY_CACHE_DIR").unwrap_or_else(|| xdg_cache_dir(home).join("pypoetry"));
    candidate(cache, "poetry cache")
}

fn dirs_conda(home: &Path) -> Candidates {
    let cache = env_path("CONDA_PKGS_DIRS")
        .and_then(|p| std::env::split_paths(&p).next())
        .unwrap_or_else(|| home.join(".conda").join("pkgs"));
    candidate(cache, "conda pkgs")
}

fn dirs_pdm(home: &Path) -> Candidates {
    let cache = env_path("PDM_CACHE_DIR").unwrap_or_else(|| xdg_cache_dir(home).join("pdm"));
    candidate(cache, "pdm cache")
}

fn dirs_go(home: &Path) -> Candidates {
    let gopath =
        configured_or_query("GOPATH", "go", &["env", "GOPATH"])?.unwrap_or_else(|| home.join("go"));
    let cache = configured_or_query("GOCACHE", "go", &["env", "GOCACHE"])?
        .unwrap_or_else(|| xdg_cache_dir(home).join("go-build"));
    let mod_cache = configured_or_query("GOMODCACHE", "go", &["env", "GOMODCACHE"])?
        .unwrap_or_else(|| gopath.join("pkg").join("mod"));
    Ok(vec![
        (cache, "go build cache".into()),
        (mod_cache, "go mod cache".into()),
    ])
}

fn dirs_gem(home: &Path) -> Candidates {
    let cache = configured_or_query("GEM_HOME", "gem", &["env", "home"])?
        .unwrap_or_else(|| home.join(".gem"))
        .join("cache");
    candidate(cache, "gem cache")
}

fn dirs_maven(home: &Path) -> Candidates {
    let cache = env_path("MAVEN_REPO_LOCAL").unwrap_or_else(|| home.join(".m2").join("repository"));
    candidate(cache, "maven dependency cache")
}

fn dirs_gradle(home: &Path) -> Candidates {
    let cache = env_path("GRADLE_USER_HOME")
        .unwrap_or_else(|| home.join(".gradle"))
        .join("caches");
    candidate(cache, "gradle caches")
}

fn dirs_pnpm(home: &Path) -> Candidates {
    let data_home = env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
    let store = data_home.join("pnpm").join("store");
    candidate(store, "pnpm store")
}

fn dirs_yarn(home: &Path) -> Candidates {
    let candidates = [
        xdg_cache_dir(home).join("yarn"),
        home.join(".yarn/berry/cache"),
    ];
    Ok(candidates
        .into_iter()
        .map(|p| (p, "yarn cache".into()))
        .collect())
}

fn dirs_bun(home: &Path) -> Candidates {
    let cache = env_path("BUN_INSTALL")
        .unwrap_or_else(|| home.join(".bun"))
        .join("install")
        .join("cache");
    candidate(cache, "bun cache")
}

fn dirs_deno(home: &Path) -> Candidates {
    let cache = env_path("DENO_DIR").unwrap_or_else(|| xdg_cache_dir(home).join("deno"));
    candidate(cache, "deno cache")
}

fn dirs_composer(home: &Path) -> Candidates {
    let cache = configured_or_query(
        "COMPOSER_CACHE_DIR",
        "composer",
        &["config", "cache-dir", "--global"],
    )?
    .unwrap_or_else(|| xdg_cache_dir(home).join("composer"));
    candidate(cache, "composer cache")
}

fn dirs_hex(home: &Path) -> Candidates {
    let cache = env_path("HEX_HOME")
        .unwrap_or_else(|| home.join(".hex"))
        .join("packages");
    candidate(cache, "hex cache")
}

fn dirs_pub(home: &Path) -> Candidates {
    let cache = env_path("PUB_CACHE").unwrap_or_else(|| home.join(".pub-cache"));
    candidate(cache, "pub cache")
}

fn dirs_nuget(home: &Path) -> Candidates {
    let cache = env_path("NUGET_PACKAGES").unwrap_or_else(|| home.join(".nuget").join("packages"));
    candidate(cache, "nuget packages")
}

fn dirs_vcpkg(_home: &Path) -> Candidates {
    let root = env_path("VCPKG_ROOT").unwrap_or_else(|| PathBuf::from("/usr/local/share/vcpkg"));
    let mut dirs = Vec::new();
    for subdir in &["buildtrees", "downloads", "packages"] {
        let cache = root.join(subdir);
        dirs.push((cache, format!("vcpkg {subdir}")));
    }
    Ok(dirs)
}

fn dirs_zypper(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/cache/zypp"), "zypper cache")
}

fn dirs_dnf(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/cache/dnf"), "dnf cache")
}

fn dirs_pacman(_home: &Path) -> Candidates {
    candidate(PathBuf::from("/var/cache/pacman/pkg"), "pacman cache")
}

// ---------------------------------------------------------------------
// Expected canonical-path shapes

fn name_in(path: &Path, names: &[&str]) -> bool {
    path.file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|name| names.contains(&name))
}

fn shape_uv(p: &Path) -> bool {
    name_in(p, &["uv", "cache"])
}
fn shape_npm(p: &Path) -> bool {
    name_in(p, &[".npm", "npm", "cache"])
}
fn shape_pnpm(p: &Path) -> bool {
    name_in(p, &["store"])
}
fn shape_yarn(p: &Path) -> bool {
    name_in(p, &["yarn", "cache"])
}
fn shape_bun(p: &Path) -> bool {
    name_in(p, &["cache"])
}
fn shape_deno(p: &Path) -> bool {
    name_in(p, &["deno", "cache"])
}
fn shape_cargo(p: &Path) -> bool {
    name_in(p, &["registry", "git"])
}
fn shape_go(p: &Path) -> bool {
    name_in(p, &["go-build"]) || p.ends_with("pkg/mod")
}
fn shape_pip(p: &Path) -> bool {
    name_in(p, &["pip", "cache"])
}
fn shape_poetry(p: &Path) -> bool {
    name_in(p, &["pypoetry", "cache"])
}
fn shape_conda(p: &Path) -> bool {
    name_in(p, &["pkgs"])
}
fn shape_pdm(p: &Path) -> bool {
    name_in(p, &["pdm", "cache"])
}
fn shape_composer(p: &Path) -> bool {
    name_in(p, &["composer", "cache"])
}
fn shape_maven(p: &Path) -> bool {
    name_in(p, &["repository"])
}
fn shape_gradle(p: &Path) -> bool {
    name_in(p, &["caches"])
}
fn shape_pub(p: &Path) -> bool {
    name_in(p, &[".pub-cache"])
}
fn shape_nuget(p: &Path) -> bool {
    name_in(p, &["packages"])
}
fn shape_mise(p: &Path) -> bool {
    name_in(p, &["mise", "cache"])
}
fn shape_brew(p: &Path) -> bool {
    name_in(p, &["Homebrew"])
}
fn shape_vcpkg(p: &Path) -> bool {
    name_in(p, &["buildtrees", "downloads", "packages"])
}
fn shape_winget(p: &Path) -> bool {
    p.file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("WinGet"))
}
fn shape_gem(p: &Path) -> bool {
    name_in(p, &["cache"])
}
fn shape_hex(p: &Path) -> bool {
    name_in(p, &["packages"])
}
fn shape_apt(p: &Path) -> bool {
    p == Path::new("/var/cache/apt/archives")
}
fn shape_snap(p: &Path) -> bool {
    p == Path::new("/var/lib/snapd/cache")
}
fn shape_journalctl(p: &Path) -> bool {
    p == Path::new("/var/log/journal")
}
fn shape_pacman(p: &Path) -> bool {
    p == Path::new("/var/cache/pacman/pkg")
}
fn shape_dnf(p: &Path) -> bool {
    p == Path::new("/var/cache/dnf")
}
fn shape_zypper(p: &Path) -> bool {
    p == Path::new("/var/cache/zypp")
}

// ---------------------------------------------------------------------
// Exact expected paths for directory-deletion tools

fn manual_cargo(path: &Path, home: &Path) -> bool {
    let root = env_path("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    path == root.join("registry") || path == root.join("git")
}
fn manual_gem(path: &Path, home: &Path) -> bool {
    let Ok(configured) = configured_or_query("GEM_HOME", "gem", &["env", "home"]) else {
        return false;
    };
    let root = configured.unwrap_or_else(|| home.join(".gem"));
    path == root.join("cache")
}
fn manual_maven(path: &Path, home: &Path) -> bool {
    path == env_path("MAVEN_REPO_LOCAL").unwrap_or_else(|| home.join(".m2/repository"))
}
fn manual_gradle(path: &Path, home: &Path) -> bool {
    let root = env_path("GRADLE_USER_HOME").unwrap_or_else(|| home.join(".gradle"));
    path == root.join("caches")
}
fn manual_hex(path: &Path, home: &Path) -> bool {
    let root = env_path("HEX_HOME").unwrap_or_else(|| home.join(".hex"));
    path == root.join("packages")
}
fn manual_snap(path: &Path, _home: &Path) -> bool {
    path == Path::new("/var/lib/snapd/cache")
}
fn manual_pacman(path: &Path, _home: &Path) -> bool {
    path == Path::new("/var/cache/pacman/pkg")
}
fn manual_winget(path: &Path, _home: &Path) -> bool {
    env_path("LOCALAPPDATA").is_some_and(|root| path == root.join("Temp/WinGet"))
}
fn manual_vcpkg(path: &Path, _home: &Path) -> bool {
    let root = env_path("VCPKG_ROOT").unwrap_or_else(|| PathBuf::from("/usr/local/share/vcpkg"));
    ["buildtrees", "downloads", "packages"]
        .iter()
        .any(|name| path == root.join(name))
}

// ---------------------------------------------------------------------
// The registry. Order matches the historical SUPPORTED_TOOLS list so
// help/error output and the default scan order are unchanged.

const TOOL_SPECS: &[ToolSpec] = &[
    ToolSpec {
        name: "uv",
        clean_cmd: Some(("uv", &["cache", "clean"])),
        dirs: dirs_uv,
        shape: shape_uv,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "npm",
        clean_cmd: Some(("npm", &["cache", "clean", "--force"])),
        dirs: dirs_npm,
        shape: shape_npm,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "pnpm",
        clean_cmd: Some(("pnpm", &["store", "prune"])),
        dirs: dirs_pnpm,
        shape: shape_pnpm,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "yarn",
        clean_cmd: Some(("yarn", &["cache", "clean"])),
        dirs: dirs_yarn,
        shape: shape_yarn,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "bun",
        clean_cmd: Some(("bun", &["pm", "cache", "rm"])),
        dirs: dirs_bun,
        shape: shape_bun,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "deno",
        clean_cmd: Some(("deno", &["clean"])),
        dirs: dirs_deno,
        shape: shape_deno,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "cargo",
        clean_cmd: None,
        dirs: dirs_cargo,
        shape: shape_cargo,
        manual_path: Some(manual_cargo),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "go",
        clean_cmd: Some(("go", &["clean", "-cache", "-modcache"])),
        dirs: dirs_go,
        shape: shape_go,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "pip",
        clean_cmd: Some(("pip", &["cache", "purge"])),
        dirs: dirs_pip,
        shape: shape_pip,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "poetry",
        clean_cmd: Some(("poetry", &["cache", "clear", "--all", "."])),
        dirs: dirs_poetry,
        shape: shape_poetry,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "conda",
        clean_cmd: Some(("conda", &["clean", "--all", "-y"])),
        dirs: dirs_conda,
        shape: shape_conda,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "pdm",
        clean_cmd: Some(("pdm", &["cache", "clear"])),
        dirs: dirs_pdm,
        shape: shape_pdm,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "gem",
        clean_cmd: None,
        dirs: dirs_gem,
        shape: shape_gem,
        manual_path: Some(manual_gem),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "composer",
        clean_cmd: Some(("composer", &["clear-cache"])),
        dirs: dirs_composer,
        shape: shape_composer,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "maven",
        clean_cmd: None,
        dirs: dirs_maven,
        shape: shape_maven,
        manual_path: Some(manual_maven),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "gradle",
        clean_cmd: None,
        dirs: dirs_gradle,
        shape: shape_gradle,
        manual_path: Some(manual_gradle),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "hex",
        clean_cmd: None,
        dirs: dirs_hex,
        shape: shape_hex,
        manual_path: Some(manual_hex),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "pub",
        // Without --force the command waits for a confirmation answer.
        clean_cmd: Some(("dart", &["pub", "cache", "clean", "--force"])),
        dirs: dirs_pub,
        shape: shape_pub,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "nuget",
        clean_cmd: Some(("dotnet", &["nuget", "locals", "all", "--clear"])),
        dirs: dirs_nuget,
        shape: shape_nuget,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "journalctl",
        clean_cmd: Some(("journalctl", &["--vacuum-time=3d"])),
        dirs: dirs_journalctl,
        shape: shape_journalctl,
        manual_path: None,
        system: true,
        explicit_only: true,
    },
    ToolSpec {
        name: "apt",
        clean_cmd: Some(("apt-get", &["clean"])),
        dirs: dirs_apt,
        shape: shape_apt,
        manual_path: None,
        system: true,
        explicit_only: false,
    },
    ToolSpec {
        name: "snap",
        clean_cmd: None,
        dirs: dirs_snap,
        shape: shape_snap,
        manual_path: Some(manual_snap),
        system: true,
        explicit_only: false,
    },
    ToolSpec {
        name: "brew",
        clean_cmd: Some(("brew", &["cleanup", "--prune=all"])),
        dirs: dirs_brew,
        shape: shape_brew,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "mise",
        clean_cmd: Some(("mise", &["cache", "clear"])),
        dirs: dirs_mise,
        shape: shape_mise,
        manual_path: None,
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "pacman",
        clean_cmd: None,
        dirs: dirs_pacman,
        shape: shape_pacman,
        manual_path: Some(manual_pacman),
        system: true,
        explicit_only: false,
    },
    ToolSpec {
        name: "dnf",
        clean_cmd: Some(("dnf", &["clean", "all"])),
        dirs: dirs_dnf,
        shape: shape_dnf,
        manual_path: None,
        system: true,
        explicit_only: false,
    },
    ToolSpec {
        name: "zypper",
        clean_cmd: Some(("zypper", &["clean"])),
        dirs: dirs_zypper,
        shape: shape_zypper,
        manual_path: None,
        system: true,
        explicit_only: false,
    },
    ToolSpec {
        name: "winget",
        clean_cmd: None,
        dirs: dirs_winget,
        shape: shape_winget,
        manual_path: Some(manual_winget),
        system: false,
        explicit_only: false,
    },
    ToolSpec {
        name: "vcpkg",
        clean_cmd: None,
        dirs: dirs_vcpkg,
        shape: shape_vcpkg,
        manual_path: Some(manual_vcpkg),
        system: false,
        explicit_only: false,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_cache_resources_are_not_cleaned_by_commands() {
        for tool in ["docker", "flatpak", "winget", "gem", "maven"] {
            assert!(clean_cmd(tool).is_none(), "unexpected command for {tool}");
        }
        assert!(!is_supported_tool("docker"));
        assert!(!is_supported_tool("flatpak"));
    }

    #[test]
    fn apt_uses_the_matching_archive_cleanup_command() {
        assert_eq!(clean_cmd("apt"), Some(("apt-get", &["clean"][..])));
    }

    #[test]
    fn native_commands_use_valid_non_interactive_arguments() {
        assert_eq!(
            clean_cmd("brew"),
            Some(("brew", &["cleanup", "--prune=all"][..]))
        );
        assert_eq!(
            clean_cmd("pub"),
            Some(("dart", &["pub", "cache", "clean", "--force"][..]))
        );
    }

    #[test]
    fn system_tools_are_supported() {
        for tool in ["apt", "snap", "pacman", "dnf", "zypper", "journalctl"] {
            assert!(is_supported_tool(tool));
            assert!(is_system_tool(tool), "{tool} should be a system tool");
        }
        assert!(!is_system_tool("npm"));
    }

    #[test]
    fn every_tool_has_a_name_and_resolvers() {
        // Guards the table-driven registry: 29 tools, no duplicate names,
        // and the default scan excludes only journalctl.
        let names = supported_tool_names();
        assert_eq!(names.len(), 29);
        assert_eq!(default_tool_names().len(), 28);
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn cargo_uses_directory_cleanup_fallback() {
        assert!(clean_cmd("cargo").is_none());
        assert!(has_expected_cache_shape(
            "cargo",
            Path::new("/home/user/.cargo/registry")
        ));
        assert!(has_expected_cache_shape(
            "cargo",
            Path::new("/home/user/.cargo/git")
        ));
    }

    #[test]
    fn journalctl_is_explicit_only() {
        assert!(is_supported_tool("journalctl"));
        let spec = tool_spec("journalctl").unwrap();
        assert!(spec.explicit_only);
        assert!(!default_tool_names().contains(&"journalctl".to_string()));
    }
}
