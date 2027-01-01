//! The built-in themes and their files in `runtime/themes/`: every theme file is built in,
//! once, under its file's name, so that a theme that `runtime/themes/vim/generate.vim` adds
//! is not left out (`:help vim-themes`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use guru::core::theme::BUILT_IN;

/// The `.toml` files under `dir`, in it and in its subdirectories.
fn theme_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(theme_files(&path)?);
        } else if path.extension().is_some_and(|e| e == "toml") {
            files.push(path);
        }
    }
    Ok(files)
}

#[test]
fn every_theme_file_is_built_in_under_its_name() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/themes");
    let files: Vec<String> = theme_files(&dir)
        .expect("the theme files can be listed")
        .iter()
        .filter_map(|path| path.file_stem()?.to_str().map(str::to_string))
        .collect();
    let on_disk: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    assert_eq!(on_disk.len(), files.len(), "two theme files have one name");

    let names: Vec<&str> = BUILT_IN.iter().map(|(name, _)| *name).collect();
    let built_in: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(built_in.len(), names.len(), "a theme is built in twice");
    assert_eq!(built_in, on_disk);
}
