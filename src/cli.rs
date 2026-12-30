use std::path::Path;

use anyhow::Result;
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use clap::{Parser, Subcommand};
use colored::Colorize;

use crate::cache::scan_cache;
use crate::clean::{clean_cache, clean_items};
use crate::display::display_results;
use crate::safety::points_to_open_dir;
use crate::scan::scan_directory;
use crate::tools;
use crate::util::home_dir_opt;

#[derive(Parser)]
#[command(
    name = "disk-cleaner",
    about = "Scan and safely remove disposable files, build artifacts, and tool caches",
    long_about = "A fast disk cleanup tool for finding and removing disposable files, build artifacts, and package-manager caches. Temporary, swap, backup, and log files require --include-files.\n\nRun without arguments to preview the current directory, and use --dry-run before any cleanup.",
    version,
    after_help = "Examples:\n  dclean\n  dclean clean --path ~/projects --dry-run\n  dclean clean --path ~/projects\n  dclean cache --dry-run\n  dclean cache --tool npm\n\nRun 'dclean <COMMAND> --help' for command-specific options."
)]
struct Cli {
    /// Omit to preview the current directory (same as `clean --dry-run`).
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan a directory for junk and optionally delete the listed items.
    ///
    /// With --dry-run this only previews what would be removed.
    #[command(
        long_about = "Recursively scan a directory for known disposable files and directories and ask for confirmation before deleting detected junk. Use --dry-run to preview the cleanup without changing files.\n\nMatched cache/build directories are treated as a single item and their contents are not listed separately.",
        after_help = "Examples:\n  dclean clean --path . --dry-run\n  dclean clean --path ~/projects"
    )]
    Clean {
        /// Directory to clean (defaults to the current directory).
        #[arg(short, long, default_value = ".", value_name = "DIR")]
        path: String,
        /// Also include temporary, swap, backup, and log files.
        #[arg(long)]
        include_files: bool,
        /// Show what would be deleted without changing anything.
        #[arg(short, long)]
        dry_run: bool,
    },
    /// Find and clean package-manager and system-tool caches.
    #[command(
        long_about = "Find caches for supported package managers and development tools. A native cleanup command must be available to clean its tool's cache. Tools without native commands use validated directory deletion.\n\nUse --dry-run first. Some system caches may require elevated permissions.",
        after_help = "Examples:\n  dclean cache --dry-run\n  dclean cache --tool npm --dry-run\n  dclean cache --tool cargo\n\nSupported tools include: uv, npm, pnpm, yarn, bun, deno, cargo, go, pip, poetry, conda, pdm, gem, composer, maven, gradle, hex, pub, nuget, apt, snap, brew, mise, pacman, dnf, zypper, winget, and vcpkg."
    )]
    Cache {
        /// Only clean this tool's cache; omit to scan all supported tools except journalctl, which must be named explicitly.
        #[arg(short, long, value_name = "TOOL")]
        tool: Option<String>,
        /// Show what would be cleaned without changing anything.
        #[arg(short, long)]
        dry_run: bool,
    },
}

/// Ask the shared y/N confirmation. Anything other than `y` cancels.
fn confirm(warning: &str) -> Result<bool> {
    println!("\n{} {}", "Warning!".red().bold(), warning);
    print!("Proceed? [y/N] ");
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    Ok(input.trim().eq_ignore_ascii_case("y"))
}

fn cmd_clean(path: &str, include_files: bool, dry_run: bool) -> Result<()> {
    println!("{} {}", "Scanning".bold().cyan(), path);
    let root = Dir::open_ambient_dir(path, ambient_authority())?;
    let result = scan_directory(path, include_files)?;
    if !points_to_open_dir(Path::new(path), &root)? {
        anyhow::bail!("scan root changed during scan; cleanup cancelled");
    }
    if result.items.is_empty() && result.skipped == 0 {
        println!("{}", "Nothing to clean.".green());
        return Ok(());
    }
    display_results(&result.items, true);
    if result.skipped > 0 {
        anyhow::bail!(
            "scan incomplete: {} paths were skipped; cleanup cancelled",
            result.skipped
        );
    }

    if !dry_run && !confirm("This will permanently delete the files listed above.")? {
        println!("Cancelled.");
        return Ok(());
    }
    if !points_to_open_dir(Path::new(path), &root)? {
        anyhow::bail!("scan root changed before cleanup; cleanup cancelled");
    }
    clean_items(
        &result.items,
        dry_run,
        include_files,
        &root,
        Path::new(path),
    )
}

fn cmd_cache(tool: Option<String>, dry_run: bool) -> Result<()> {
    if home_dir_opt().is_none() {
        anyhow::bail!("cannot locate the home directory: set HOME (or USERPROFILE)");
    }
    let explicit = tool.is_some();
    let tools_list = match tool {
        Some(t) if tools::is_supported_tool(&t) => vec![t],
        Some(t) if matches!(t.as_str(), "docker" | "flatpak") => {
            anyhow::bail!("{t} requires manual cleanup and is not supported by the cache command")
        }
        Some(t) => anyhow::bail!(
            "unsupported tool '{t}'; supported tools: {}",
            tools::supported_tool_names().join(", ")
        ),
        None => tools::default_tool_names(),
    };

    println!(
        "{} {}",
        "Scanning caches for:".bold().cyan(),
        tools_list.join(", ")
    );
    let result = scan_cache(&tools_list, explicit)?;
    if result.items.is_empty() && result.skipped == 0 {
        println!("{}", "No caches found.".green());
        return Ok(());
    }
    display_results(&result.items, true);
    if result.skipped > 0 {
        anyhow::bail!(
            "cache scan incomplete: {} paths were skipped; cleanup cancelled",
            result.skipped
        );
    }

    if !dry_run
        && !confirm(
            "This will run native cleanup commands for the listed tools or delete the listed directories. Native commands may clean additional caches managed by those tools.",
        )?
    {
        println!("Cancelled.");
        return Ok(());
    }
    clean_cache(&result.items, dry_run, &result.cache_parents)
}

pub(crate) fn run() -> Result<()> {
    match Cli::parse().command {
        // No subcommand: preview the current directory.
        None => cmd_clean(".", false, true),
        Some(Commands::Clean {
            path,
            include_files,
            dry_run,
        }) => cmd_clean(&path, include_files, dry_run),
        Some(Commands::Cache { tool, dry_run }) => cmd_cache(tool, dry_run),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_exposes_package_version() {
        assert_eq!(
            Cli::command().get_version(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }
}
