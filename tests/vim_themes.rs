//! The script that makes guru's themes of Vim's color schemes
//! (`runtime/themes/vim/generate.vim`), run with Vim: its own checks, the schemes it refuses,
//! groups with names TOML keys cannot take bare, and that the committed themes are what it
//! makes (`:help vim-themes`, review M-1 and M-2). Without `vim`, local runs skip these tests
//! with a notice; CI fails instead.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use guru::core::theme::{Color, ColorDepth, Theme};

fn vim_available() -> bool {
    Command::new("vim")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Returns `true` if `vim` can run the test, and otherwise skips it with a notice, except in
/// CI, where the test fails.
fn have_vim(test: &str) -> bool {
    if vim_available() {
        return true;
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "vim is required in CI for the tests of the Vim theme script"
    );
    eprintln!("NOTICE: vim not found; skipping {test}");
    false
}

/// The Vim themes' directory in the repository.
fn themes_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/themes/vim")
}

/// `path` as a Vim string literal.
fn vim_string(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| io::Error::other(format!("not UTF-8: {}", path.display())))?;
    Ok(format!("'{}'", text.replace('\'', "''")))
}

/// Runs the script in `cwd` with the variables `vars` set, as `let g:{name} = {value}`.
fn generate(cwd: &Path, vars: &[(&str, String)]) -> io::Result<Output> {
    let mut command = Command::new("vim");
    command
        .args(["-N", "-u", "NONE", "-i", "NONE", "-n", "-es"])
        .current_dir(cwd);
    for (name, value) in vars {
        command.arg("--cmd").arg(format!("let g:{name} = {value}"));
    }
    command
        .arg("-S")
        .arg(themes_dir().join("generate.vim"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A runtime directory whose `colors/` holds `schemes`, each a file name and its text.
fn runtime_with(dir: &Path, schemes: &[(&str, &str)]) -> io::Result<PathBuf> {
    let colors = dir.join("colors");
    std::fs::create_dir_all(&colors)?;
    for (file, text) in schemes {
        std::fs::write(colors.join(file), text)?;
    }
    Ok(dir.to_path_buf())
}

/// The names of the files in `dir`, sorted.
fn file_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let name = name
            .into_string()
            .map_err(|name| io::Error::other(format!("not UTF-8: {name:?}")))?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

const FINE: &str = "hi clear\nlet g:colors_name = 'fine'\nset background=dark\n\
                    hi Normal guifg=#ffffff guibg=#000000\n";

#[test]
fn the_vim_theme_script_passes_its_own_checks() -> io::Result<()> {
    if !have_vim("the Vim theme script's own checks") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let output = generate(dir.path(), &[("themes_self_test", "1".to_string())])?;
    assert!(output.status.success(), "{}", stdout(&output));
    Ok(())
}

/// Review M-1 and M-2: a scheme whose file name is no theme name is refused before Vim runs
/// anything with its name, a scheme that fails is reported with its name, even one that
/// sets no `g:colors_name`, and when any fails, no file is written.
#[test]
fn hostile_and_broken_schemes_are_reported_and_nothing_is_written() -> io::Result<()> {
    if !have_vim("the Vim theme script's refused schemes") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let injected = "fine|call mkdir('pwned')";
    let source = runtime_with(
        &dir.path().join("source"),
        &[
            ("fine.vim", FINE),
            (&format!("{injected}.vim"), FINE),
            (
                "broken.vim",
                "hi clear\nlet g:colors_name = 'broken'\ncall NoSuchFunction()\n",
            ),
            (
                "nameless.vim",
                "hi clear\nhi Comment guifg=NoSuchColorName\n",
            ),
            ("dark.vim", &FINE.replace("'fine'", "'dark'")),
        ],
    )?;
    let output_dir = dir.path().join("output");
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&output_dir)?;
    std::fs::create_dir_all(&cwd)?;

    let output = generate(
        &cwd,
        &[
            ("themes_source", vim_string(&source)?),
            ("themes_output", vim_string(&output_dir)?),
        ],
    )?;
    let text = stdout(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("No theme was written."), "{text}");
    assert!(
        text.contains(&format!("{injected}: not a theme name guru takes")),
        "{text}"
    );
    assert!(
        !cwd.join("pwned").exists(),
        "the file name ran as a command"
    );
    assert!(text.contains("broken: ") && text.contains("E117"), "{text}");
    assert!(text.contains("nameless: "), "{text}");
    assert!(!text.contains("E121"), "{text}");
    assert!(
        text.contains("dark: makes the theme dark, one of guru's own"),
        "{text}"
    );
    assert!(file_names(&output_dir)?.is_empty(), "{text}");
    Ok(())
}

/// An error outside any scheme, such as a source without a `colors` directory, is reported
/// with an error code, not ended silently.
#[test]
fn a_source_without_colors_is_reported() -> io::Result<()> {
    if !have_vim("the Vim theme script's missing colors directory") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let output_dir = dir.path().join("output");
    std::fs::create_dir_all(&output_dir)?;
    let output = generate(
        dir.path(),
        &[
            ("themes_source", vim_string(dir.path())?),
            ("themes_output", vim_string(&output_dir)?),
        ],
    )?;
    let text = stdout(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains("generate.vim: ") && text.contains("E484"),
        "{text}"
    );
    assert!(file_names(&output_dir)?.is_empty(), "{text}");
    Ok(())
}

/// Review M-1: groups named as TOML keys cannot be bare (`Foo.Bar`) or with a `\` are
/// written as TOML that guru reads back, a header's control characters are left out, and
/// the source directory's name may hold commas, spaces, and wildcards.
#[test]
fn groups_with_any_name_make_a_theme_guru_reads() -> io::Result<()> {
    if !have_vim("the Vim theme script's TOML") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let scheme = "\" Name:         odd\n\
                  \" Description:  colored \u{1b}[31mtext\u{7}\n\
                  \n\
                  hi clear\n\
                  let g:colors_name = 'odd'\n\
                  set background=dark\n\
                  hi Normal guifg=#ffffff guibg=#000000\n\
                  hi Foo.Bar guifg=#00ff00\n\
                  hi Back\\slash guifg=#ff0000\n\
                  hi! link Comment Foo.Bar\n\
                  hi! link Type Back\\slash\n";
    let source = runtime_with(
        &dir.path().join("schemes [1], *more*"),
        &[("odd.vim", scheme)],
    )?;
    let output_dir = dir.path().join("output");
    std::fs::create_dir_all(&output_dir)?;

    let output = generate(
        dir.path(),
        &[
            ("themes_source", vim_string(&source)?),
            ("themes_output", vim_string(&output_dir)?),
        ],
    )?;
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    assert_eq!(file_names(&output_dir)?, ["LICENSE", "odd.toml"], "{text}");

    let toml = std::fs::read_to_string(output_dir.join("odd.toml"))?;
    assert!(
        toml.contains("# Description:  colored [31mtext\n"),
        "{toml}"
    );
    let theme = Theme::parse("odd", &toml, "odd.toml", ColorDepth::TrueColor)
        .unwrap_or_else(|e| panic!("{e}\n{toml}"));
    assert_eq!(
        theme.lookup_group("Comment").fg,
        Some(Color::Rgb(0, 0xff, 0))
    );
    assert_eq!(theme.lookup_group("Type").fg, Some(Color::Rgb(0xff, 0, 0)));

    let license = std::fs::read_to_string(output_dir.join("LICENSE"))?;
    assert!(
        license.starts_with("=== begin of license ===\n"),
        "{license}"
    );
    assert!(license.ends_with("\n=== end of license ===\n"), "{license}");
    Ok(())
}

/// The committed themes and license are what the script makes, when the installed Vim is
/// the one that made them; another Vim's schemes differ, and the test is skipped.
#[test]
fn the_committed_vim_themes_are_what_the_script_makes() -> io::Result<()> {
    if !have_vim("the comparison of the committed Vim themes") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let output_dir = dir.path().join("output");
    std::fs::create_dir_all(&output_dir)?;
    let output = generate(dir.path(), &[("themes_output", vim_string(&output_dir)?)])?;
    let text = stdout(&output);
    let version = text.lines().next().unwrap_or_default();
    let committed = themes_dir();
    let made_with = std::fs::read_to_string(committed.join("vim.toml"))?;
    if !made_with.contains(&format!(" of {version} by ")) {
        eprintln!(
            "NOTICE: the Vim themes were made with another Vim than this {version:?}; \
             skipping their comparison"
        );
        return Ok(());
    }
    assert!(output.status.success(), "{text}");

    let committed_files: Vec<String> = file_names(&committed)?
        .into_iter()
        .filter(|name| name.ends_with(".toml") || name == "LICENSE")
        .collect();
    assert_eq!(file_names(&output_dir)?, committed_files, "{text}");
    for name in committed_files {
        let made = std::fs::read(output_dir.join(&name))?;
        let kept = std::fs::read(committed.join(&name))?;
        assert!(
            made == kept,
            "runtime/themes/vim/{name} is not what generate.vim makes; run it again"
        );
    }
    Ok(())
}
