//! This module contains the functions for traversing the directory and processing the files.
use crate::configuration::Code2PromptConfig;
use crate::filter::{build_globset, should_include_file};
use crate::sort::{FileSortMethod, sort_files, sort_tree};
use crate::tokenizer::count_tokens;
use crate::util::strip_utf8_bom;
use anyhow::Result;
use ignore::WalkBuilder;
use ignore::overrides::OverrideBuilder;
use log::{debug, warn};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use termtree::Tree;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EntryMetadata {
    pub is_dir: bool,
    pub is_symlink: bool,
}

impl From<&std::fs::Metadata> for EntryMetadata {
    fn from(meta: &std::fs::Metadata) -> Self {
        Self {
            is_dir: meta.is_dir(),
            is_symlink: meta.is_symlink(),
        }
    }
}

/// Traverses the directory and returns the string representation of the tree and the vector of JSON file representations.
///
/// This function uses the provided configuration to determine which files to include, how to format them,
/// and how to structure the directory tree.
///
/// # Arguments
///
/// * `config` - Configuration object containing path, include/exclude patterns, and other settings
/// * `selection_engine` - Optional SelectionEngine for advanced file selection with user actions
///
/// # Returns
///
/// * `Result<(String, Vec<serde_json::Value>)>` - A tuple containing the string representation of the directory
///   tree and a vector of JSON representations of the files
pub fn traverse_directory(
    config: &Code2PromptConfig,
    mut selection_engine: Option<&mut crate::selection::SelectionEngine>,
) -> Result<(String, Vec<serde_json::Value>)> {
    // ~~~ Initialization ~~~
    let canonical_root_path = config.path.canonicalize()?;
    let parent_directory = label(&canonical_root_path);

    let include_globset = build_globset(&config.include_patterns);
    let exclude_globset = build_globset(&config.exclude_patterns);

    // ~~~ Build the overrides for extra_include_patterns ~~~
    let overrides_opt = if !config.extra_include_patterns.is_empty() {
        let mut ob = OverrideBuilder::new(&canonical_root_path);
        let _ = ob.case_insensitive(false);
        for pat in &config.extra_include_patterns {
            // Only whitelist patterns; we don't support '!' here on purpose
            ob.add(pat).map_err(|e| anyhow::anyhow!(e))?;
        }
        Some(ob.build().map_err(|e| anyhow::anyhow!(e))?)
    } else {
        None
    };

    // ~~~ Build the normal walker (unchanged) ~~~
    let mut base_walker = WalkBuilder::new(&canonical_root_path);
    base_walker
        .hidden(!config.hidden)
        .git_ignore(!config.no_ignore)
        .follow_links(config.follow_symlinks);

    // Add .promptignore support unless disabled
    if !config.no_promptignore {
        // Add local .promptignore
        let local_promptignore = canonical_root_path.join(".promptignore");
        if local_promptignore.exists() {
            base_walker.add_custom_ignore_filename(".promptignore");
            debug!("Added local .promptignore file");
        } else {
            debug!("Local .promptignore file does not exist");
        }

        // Add global ~/.promptignore
        if let Some(home_dir) = dirs::home_dir() {
            let global_promptignore = home_dir.join(".promptignore");
            if global_promptignore.exists() {
                base_walker.add_ignore(&global_promptignore);
                debug!("Added global .promptignore file");
            } else {
                debug!("Global .promptignore file does not exist");
            }
        }
    }

    // Add custom ignore files
    for ignore_file in &config.extra_ignore_files {
        let ignore_path = canonical_root_path.join(ignore_file);
        if ignore_path.exists() {
            base_walker.add_custom_ignore_filename(ignore_file);
            debug!("Added custom ignore file: {}", ignore_file);
        } else {
            warn!("Custom ignore file does not exist: {}", ignore_file);
        }
    }

    let base_iter = base_walker.build().filter_map(|e| e.ok());

    // ~~~ Build the resurrect walker only if overrides exist ~~~
    let resurrect_iter = if let Some(ov) = overrides_opt.clone() {
        let mut wb = WalkBuilder::new(&canonical_root_path);
        wb.standard_filters(false)
          .follow_links(config.follow_symlinks)
          // resurrect via overrides
          .overrides(ov);

        Some(wb.build().filter_map(|e| e.ok()))
    } else {
        None
    };

    // ~~~ Materialize a union of file paths ~~~
    let mut selected_files: HashSet<PathBuf> = HashSet::new();

    // Collect from base walker
    for entry in base_iter {
        if entry.path().is_file() {
            // Apply your *existing* gating (selection_engine OR include/exclude)
            if let Ok(relative) = entry.path().strip_prefix(&canonical_root_path) {
                let base_match = if let Some(engine) = selection_engine.as_mut() {
                    engine.is_selected(relative)
                } else {
                    should_include_file(relative, &include_globset, &exclude_globset)
                };
                if base_match {
                    selected_files.insert(entry.path().to_path_buf());
                }
            }
        }
    }

    // Collect resurrected files: these are included regardless of base filters
    if let Some(iter) = resurrect_iter {
        for entry in iter {
            let path = entry.path();
            if path.is_file() {
                selected_files.insert(path.to_path_buf());
                if let Ok(rel) = path.strip_prefix(&canonical_root_path) {
                    log::info!(target: "included_files",
                        "Resurrected by -I: {}", rel.display());
                }
            }
        }
    }

    // ~~~ Build the tree and files vector from the union ~~~
    let mut tree = Tree::new(parent_directory.to_owned());
    let mut files = Vec::new();

    let mut all_paths: Vec<_> = selected_files.into_iter().collect();
    all_paths.sort();

    for abs_path in all_paths {
        let rel = abs_path.strip_prefix(&canonical_root_path).unwrap();

        // --- Directory Tree (ensure parents are shown) ---
        let mut current_tree = &mut tree;
        for component in rel.components() {
            let name = component.as_os_str().to_string_lossy().to_string();
            current_tree = if let Some(pos) = current_tree.leaves.iter_mut().position(|c| c.root == name)
            { &mut current_tree.leaves[pos] } else {
                current_tree.leaves.push(Tree::new(name));
                current_tree.leaves.last_mut().unwrap()
            };
        }

        // --- File processing (your existing code) ---
        if let Ok(metadata) = fs::metadata(&abs_path) {
            if let Ok(code_bytes) = fs::read(&abs_path) {
                let clean_bytes = strip_utf8_bom(&code_bytes);
                let code = String::from_utf8_lossy(clean_bytes);

                let code_block = wrap_code_block(
                    &code,
                    abs_path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                    config.line_numbers,
                    config.no_codeblock,
                );

                if !code.trim().is_empty() && !code.contains(char::REPLACEMENT_CHARACTER) {
                    // ~~~ Filepath ~~~
                    let file_path = if config.absolute_path {
                        abs_path.to_string_lossy().to_string()
                    } else {
                        rel.to_string_lossy().to_string()
                    };

                    // ~~~ File JSON Representation ~~~
                    let mut file_entry = serde_json::Map::new();
                    file_entry.insert("path".to_string(), json!(file_path));
                    file_entry.insert(
                        "extension".to_string(),
                        json!(abs_path.extension().and_then(|ext| ext.to_str()).unwrap_or("")),
                    );
                    file_entry.insert("code".to_string(), json!(code_block));

                    // Store metadata
                    let entry_meta = EntryMetadata::from(&metadata);
                    file_entry
                        .insert("metadata".to_string(), serde_json::to_value(entry_meta)?);

                    // Add token count for the file only if token map is enabled
                    if config.token_map_enabled {
                        let token_count = count_tokens(&code, &config.encoding);
                        file_entry.insert("token_count".to_string(), json!(token_count));
                    }

                    // If date sorting is requested, record the file modification time.
                    if let Some(method) = config.sort_method
                        && (method == FileSortMethod::DateAsc
                            || method == FileSortMethod::DateDesc)
                    {
                        let mod_time = metadata
                            .modified()
                            .ok()
                            .and_then(|mtime| {
                                mtime.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()
                            })
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        file_entry.insert("mod_time".to_string(), json!(mod_time));
                    }
                    files.push(serde_json::Value::Object(file_entry));
                    debug!(target: "included_files", "Included file: {}", file_path);
                } else {
                    debug!("Excluded file (empty or invalid UTF-8): {}", abs_path.display());
                }
            } else {
                debug!("Failed to read file: {}", abs_path.display());
            }
        }
    }

    // ~~~ Sorting ~~~
    sort_tree(&mut tree, config.sort_method);
    sort_files(&mut files, config.sort_method);

    Ok((tree.to_string(), files))
}

/// Returns the file name or the string representation of the path.
///
/// # Arguments
///
/// * `p` - The path to label.
///
/// # Returns
///
/// * `String` - The file name or string representation of the path.
pub fn label<P: AsRef<Path>>(p: P) -> String {
    let path = p.as_ref();
    if path.file_name().is_none() {
        let current_dir = std::env::current_dir().unwrap();
        current_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(".")
            .to_owned()
    } else {
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_owned()
    }
}

/// Wraps the code block with a delimiter and adds line numbers if required.
///
/// # Arguments
///
/// * `code` - The code block to wrap.
/// * `extension` - The file extension of the code block.
/// * `line_numbers` - Whether to add line numbers to the code.
/// * `no_codeblock` - Whether to not wrap the code block with a delimiter.
///
/// # Returns
///
/// * `String` - The wrapped code block.
fn wrap_code_block(code: &str, extension: &str, line_numbers: bool, no_codeblock: bool) -> String {
    let delimiter = "`".repeat(3);
    let mut code_with_line_numbers = String::new();

    if line_numbers {
        for (line_number, line) in code.lines().enumerate() {
            code_with_line_numbers.push_str(&format!("{:4} | {}\n", line_number + 1, line));
        }
    } else {
        code_with_line_numbers = code.to_string();
    }

    if no_codeblock {
        code_with_line_numbers
    } else {
        format!(
            "{}{}\n{}\n{}",
            delimiter, extension, code_with_line_numbers, delimiter
        )
    }
}
