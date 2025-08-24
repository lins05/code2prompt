use colored::*;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct FileTokenInfo {
    pub path: String,
    pub tokens: usize,
    pub percentage: f64,
}

/// Extract and sort files by token count
pub fn get_top_files_by_tokens(
    files: &[Value],
    total_tokens: usize,
    count: usize,
) -> Vec<FileTokenInfo> {
    let mut file_tokens: Vec<FileTokenInfo> = files
        .iter()
        .filter_map(|file| {
            if let (Some(path_str), Some(tokens)) = (
                file.get("path").and_then(|p| p.as_str()),
                file.get("token_count").and_then(|t| t.as_u64()),
            ) {
                let tokens = tokens as usize;
                let percentage = if total_tokens > 0 {
                    (tokens as f64 / total_tokens as f64) * 100.0
                } else {
                    0.0
                };
                
                Some(FileTokenInfo {
                    path: path_str.to_string(),
                    tokens,
                    percentage,
                })
            } else {
                None
            }
        })
        .collect();

    // Sort by token count in descending order
    file_tokens.sort_by(|a, b| b.tokens.cmp(&a.tokens));
    
    // Take only the requested number of files
    file_tokens.truncate(count);
    
    file_tokens
}

/// Display the top files in a formatted table
pub fn display_top_files(top_files: &[FileTokenInfo], requested_count: usize) {
    if top_files.is_empty() {
        return;
    }

    let actual_count = top_files.len().min(requested_count);
    
    println!(
        "\n{}{}{} Top {} Files by Token Count:",
        "[".bold().white(),
        "i".bold().blue(),
        "]".bold().white(),
        actual_count
    );

    // Calculate the maximum width needed for formatting
    let max_token_width = top_files
        .iter()
        .map(|f| format_tokens(f.tokens).len())
        .max()
        .unwrap_or(5)
        .max(5); // Minimum width for "tokens"

    // Find the longest path for alignment
    let max_path_width = top_files
        .iter()
        .map(|f| f.path.len())
        .max()
        .unwrap_or(20)
        .max(20) // Minimum width
        .min(60); // Maximum width to prevent overly long lines

    for (index, file) in top_files.iter().enumerate() {
        let rank = format!("{:>2}.", index + 1);
        let formatted_tokens = format_tokens(file.tokens);
        let percentage = format!("({:>5.1}%)", file.percentage);
        
        // Truncate path if it's too long
        let display_path = if file.path.len() > max_path_width {
            format!("...{}", &file.path[file.path.len() - (max_path_width - 3)..])
        } else {
            file.path.clone()
        };

        println!(
            "  {} {:<width$} - {:>token_width$} tokens {}",
            rank.bold().cyan(),
            display_path,
            formatted_tokens.green(),
            percentage.dimmed(),
            width = max_path_width,
            token_width = max_token_width
        );
    }
}

/// Format token count with K/M suffixes (reusing logic from token_map.rs)
fn format_tokens(tokens: usize) -> String {
    if tokens >= 1_000_000 {
        let millions = (tokens + 500_000) / 1_000_000;
        format!("{}M", millions)
    } else if tokens >= 1_000 {
        let thousands = (tokens + 500) / 1_000;
        format!("{}K", thousands)
    } else {
        format!("{}", tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_format_tokens() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1K");
        assert_eq!(format_tokens(1_500), "2K");
        assert_eq!(format_tokens(1_000_000), "1M");
        assert_eq!(format_tokens(2_499_999), "2M");
        assert_eq!(format_tokens(2_500_000), "3M");
    }

    #[test]
    fn test_get_top_files_by_tokens() {
        let files = vec![
            json!({"path": "file1.rs", "token_count": 1000}),
            json!({"path": "file2.rs", "token_count": 2000}),
            json!({"path": "file3.rs", "token_count": 500}),
            json!({"path": "file4.rs", "token_count": 1500}),
        ];

        let top_files = get_top_files_by_tokens(&files, 5000, 3);
        
        assert_eq!(top_files.len(), 3);
        assert_eq!(top_files[0].path, "file2.rs");
        assert_eq!(top_files[0].tokens, 2000);
        assert_eq!(top_files[0].percentage, 40.0);
        
        assert_eq!(top_files[1].path, "file4.rs");
        assert_eq!(top_files[1].tokens, 1500);
        assert_eq!(top_files[1].percentage, 30.0);
        
        assert_eq!(top_files[2].path, "file1.rs");
        assert_eq!(top_files[2].tokens, 1000);
        assert_eq!(top_files[2].percentage, 20.0);
    }

    #[test]
    fn test_get_top_files_empty() {
        let files = vec![];
        let top_files = get_top_files_by_tokens(&files, 0, 10);
        assert!(top_files.is_empty());
    }

    #[test]
    fn test_get_top_files_no_token_count() {
        let files = vec![
            json!({"path": "file1.rs"}), // No token_count field
        ];
        let top_files = get_top_files_by_tokens(&files, 1000, 10);
        assert!(top_files.is_empty());
    }
}