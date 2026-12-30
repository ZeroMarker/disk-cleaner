use colored::Colorize;

use crate::scan::JunkFile;

pub(crate) fn format_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

pub(crate) fn truncate_path(path: &str, max_chars: usize) -> String {
    let char_count = path.chars().count();
    if char_count <= max_chars {
        return path.to_owned();
    }

    let suffix_len = max_chars.saturating_sub(3);
    let suffix: String = path.chars().skip(char_count - suffix_len).collect();
    format!("...{suffix}")
}

pub(crate) fn display_results(junk: &[JunkFile], show_all: bool) {
    if junk.is_empty() {
        println!("{}", "No junk files found.".green());
        return;
    }

    let total: u64 = junk.iter().map(|j| j.size).sum();
    println!(
        "\n{} Found {} items totaling approximately {} of matched content\n",
        "Scan Results:".bold().cyan(),
        junk.len().to_string().yellow(),
        format_size(total).red().bold()
    );

    println!(
        "  {:<60} {:>10}  {}",
        "Path".bold(),
        "Size".bold(),
        "Category".bold()
    );
    println!("  {}", "-".repeat(90));

    for item in junk.iter().take(if show_all { junk.len() } else { 50 }) {
        let path_str = item.path.display().to_string();
        let display = if show_all {
            path_str
        } else {
            truncate_path(&path_str, 58)
        };
        println!(
            "  {:<60} {:>10}  {}",
            display,
            format_size(item.size),
            item.category
        );
    }

    if !show_all && junk.len() > 50 {
        println!(
            "\n  {} and {} more items...",
            "...".dimmed(),
            (junk.len() - 50).to_string().yellow()
        );
    }

    println!(
        "\n  {} {}",
        "Total matched size:".bold(),
        format_size(total).red().bold()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_binary_sizes() {
        assert_eq!(format_size(1024), "1.00 KB");
        assert_eq!(format_size(1_048_576), "1.00 MB");
    }

    #[test]
    fn truncates_utf8_paths_at_character_boundaries() {
        let path = format!("/tmp/{}/artifact.log", "项目".repeat(40));
        let display = truncate_path(&path, 58);

        assert_eq!(display.chars().count(), 58);
        assert!(display.starts_with("..."));
        assert!(display.ends_with("artifact.log"));
    }
}
