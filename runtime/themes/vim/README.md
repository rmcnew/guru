# Vim's color schemes as guru themes

The `.toml` files here are guru themes made from the color schemes that come with Vim
(`$VIMRUNTIME/colors/*.vim`). guru builds them in with its own themes in `runtime/themes/`;
`:help vim-themes` describes them to users.

## License

Vim's color schemes are distributed under the Vim license, and so are these themes, which are
translations of them. The license's text is in [`LICENSE`](LICENSE), copied by the script
from Vim's `doc/uganda.txt` with the markers around it, and each theme keeps the header of the
scheme it comes from, with its authors and maintainers. The Vim license is compatible with the
GNU GPL (its clause II.2.e), and so with guru's GNU AGPL. guru's binary builds the themes in,
so the release archive carries `LICENSE` too, at `runtime/themes/vim/LICENSE`
(`.github/workflows/release.yml`).

## Making the themes

[`generate.vim`](generate.vim) makes them, with the Vim whose schemes are wanted:

```sh
vim -N -u NONE -i NONE -es -S runtime/themes/vim/generate.vim
```

Vim loads each scheme with syntax highlighting and `termguicolors` on, and the theme takes each
group as Vim then has it: a link to another group, or the GUI colors and attributes (`guifg`,
`guibg`, `gui`), with color names resolved to `#rrggbb`. A scheme with a light and a dark
version (one that keeps the `background` it is loaded with) makes two themes, `{name}` (dark)
and `{name}-light`; Vim's `default` scheme is named `vim`, as in Neovim. Only Vim's own
runtime files take part (`runtimepath` is `$VIMRUNTIME` alone and `packpath` is empty), and a
scheme whose file name is not a theme name guru takes is refused. If any scheme fails, the
script prints the errors, writes no file, and exits with an error code.

Run the script again rather than editing a theme. When it adds or removes a theme, change
`BUILT_IN` in `src/core/theme/mod.rs` to match; a test checks that every theme file is built
in. When guru gets a new highlight group, add it to the script's list too; a test checks that
every group of guru's is there. [`tests/vim_themes.rs`](../../../tests/vim_themes.rs) runs the
script with Vim: its own checks, schemes it must refuse or report, groups with unusual names,
and, when the installed Vim is the one that made them, that the committed themes are what it
makes.
