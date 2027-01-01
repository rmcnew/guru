//! The built-in themes and their files in `runtime/themes/`: every theme file is built in,
//! once, under its file's name, so that a theme that `runtime/themes/vim/generate.vim` adds
//! is not left out (`:help vim-themes`). The themes made from Vim's color schemes are under
//! the Vim license, whose whole text goes with them, in the repository and in the release
//! archive, which holds the binary that builds them in.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use guru::core::theme::BUILT_IN;

/// The repository's root.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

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
    let files: Vec<String> = theme_files(&root().join("runtime/themes"))
        .expect("the theme files can be listed")
        .iter()
        .map(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_else(|| panic!("a theme file's name is UTF-8: {}", path.display()))
                .to_string()
        })
        .collect();
    let on_disk: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    assert_eq!(on_disk.len(), files.len(), "two theme files have one name");

    let names: Vec<&str> = BUILT_IN.iter().map(|(name, _)| *name).collect();
    let built_in: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(built_in.len(), names.len(), "a theme is built in twice");
    assert_eq!(built_in, on_disk);
}

/// The license of the Vim themes is the whole of the Vim license, as `uganda.txt` marks it
/// (review H-1).
#[test]
fn the_vim_themes_license_is_the_whole_vim_license() {
    let license = std::fs::read_to_string(root().join("runtime/themes/vim/LICENSE"))
        .expect("the Vim themes' license is readable");
    assert!(
        license.starts_with("=== begin of license ===\n"),
        "{license}"
    );
    assert!(license.ends_with("\n=== end of license ===\n"), "{license}");
    for clause in ["VIM LICENSE", "\nI) ", "\nII) ", "\nIII) ", "\nIV) "] {
        assert!(license.contains(clause), "the license lacks {clause:?}");
    }
}

/// The files that the release workflow puts in the release archive beside the binary: the
/// words of its `for file in ...; do` line, if it has one.
fn release_documents(workflow: &str) -> Option<Vec<&str>> {
    let line = workflow
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("for file in ")?.strip_suffix("; do"))?;
    Some(line.split_whitespace().collect())
}

/// The relative links of the README's License section, if it has one.
fn license_links(readme: &str) -> Option<Vec<&str>> {
    let (_, rest) = readme.split_once("\n## License\n")?;
    let section = rest.split("\n## ").next().unwrap_or(rest);
    let links = section
        .split("](")
        .skip(1)
        .filter_map(|rest| rest.split_once(')').map(|(target, _)| target))
        .filter(|target| !target.contains("://") && !target.starts_with('#'))
        .collect();
    Some(links)
}

/// Review H-1: the release archive holds the binary, which builds in the themes made from
/// Vim's color schemes, so it carries the Vim license too, at its path in the repository, as
/// every file the README's License section links to, so that the links work there.
#[test]
fn the_release_archive_carries_the_vim_license_and_the_readmes_license_links() {
    let workflow = std::fs::read_to_string(root().join(".github/workflows/release.yml"))
        .expect("release.yml is readable");
    let documents = release_documents(&workflow)
        .expect("release.yml lists the archive's documents in a `for file in ...; do` line");
    assert!(
        documents.contains(&"runtime/themes/vim/LICENSE"),
        "{documents:?}"
    );
    for document in &documents {
        assert!(root().join(document).is_file(), "{document} is not a file");
    }
    let readme = std::fs::read_to_string(root().join("README.md")).expect("README.md");
    let links = license_links(&readme).expect("the README has a License section");
    assert!(
        links.contains(&"runtime/themes/vim/LICENSE"),
        "the README's License section links to the Vim license: {links:?}"
    );
    for link in links {
        assert!(
            documents.contains(&link),
            "the README links to {link}, which the release archive lacks: {documents:?}"
        );
    }
}

/// Review M-3: both lists of differences from Vim, `:help diff-screen` and the README's, say
/// that Vim's color schemes are built in, and how their names differ from Vim's.
#[test]
fn both_lists_of_differences_from_vim_name_the_vim_themes() {
    for (file, link) in [
        ("runtime/doc/differences.md", Some("([vim-themes](#))")),
        ("README.md", None),
    ] {
        let text = std::fs::read_to_string(root().join(file)).expect("readable");
        let bullet = text
            .split("\n- ")
            .find(|bullet| bullet.starts_with("Highlighting comes from"))
            .unwrap_or_else(|| panic!("{file} has a bullet on highlighting"));
        let bullet = bullet.split_whitespace().collect::<Vec<_>>().join(" ");
        for words in [
            "Vim's own color schemes are built in as themes",
            "a scheme's light version is `{name}-light`",
            "Vim's `default` scheme is `vim`",
        ]
        .into_iter()
        .chain(link)
        {
            assert!(bullet.contains(words), "{file} lacks {words:?}: {bullet}");
        }
    }
}
