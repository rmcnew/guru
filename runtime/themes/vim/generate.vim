" Makes guru themes of Vim's color schemes: one TOML file in this directory for each scheme
" in $VIMRUNTIME/colors, and a second one for a scheme with a light and a dark version.
"
" Run it from anywhere with the Vim whose schemes are wanted:
"
"     vim -N -u NONE -i NONE -es -S runtime/themes/vim/generate.vim
"
" Vim loads each scheme with syntax highlighting and 'termguicolors' on, and the theme takes
" each group as Vim then has it: a link to another group, or the GUI colors and attributes
" (guifg, guibg, gui), with every color name resolved to #rrggbb. This is the scheme as GVim
" draws it; guru downsamples the colors on terminals with fewer. A scheme that keeps the
" 'background' it is loaded with has two versions: {name} is the dark one, and {name}-light
" the light one. Vim's default scheme is named vim, as in Neovim. The themes are distributed
" under the Vim license (LICENSE in this directory), and each keeps its scheme's header.
"
" Groups that Vim does not have are left out, so that guru's default links style them
" (src/core/theme/mod.rs), except those Vim draws with another group: Whitespace, the spaces
" and tabs of 'listchars', links to SpecialKey, as Vim draws them.
"
" The run prints the themes it made, the theme files that no scheme makes any longer, and any
" errors, and exits with an error code when there are errors.

let s:dir = expand('<sfile>:p:h')

" guru's highlight groups (Group in src/core/theme/mod.rs; a test there checks that each is
" listed here), then Vim's syntax groups (:help group-name).
let s:screen = [
      \ 'Normal', 'NonText', 'EndOfBuffer', 'SpecialKey', 'Whitespace', 'LineNr',
      \ 'CursorLineNr', 'CursorLine', 'SignColumn', 'StatusLine', 'StatusLineNC', 'VertSplit',
      \ 'TabLine', 'TabLineSel', 'TabLineFill', 'Title', 'ErrorMsg', 'WarningMsg', 'MoreMsg',
      \ 'ModeMsg', 'Question', 'Visual', 'Search', 'IncSearch', 'MatchParen', 'Pmenu',
      \ 'PmenuSel', 'PmenuMatch', 'PmenuMatchSel', 'Directory', 'FloatBorder',
      \ 'DiagnosticError', 'DiagnosticWarn', 'DiagnosticInfo', 'DiagnosticHint',
      \ 'DiagnosticUnderlineError', 'DiagnosticUnderlineWarn', 'DiagnosticUnderlineInfo',
      \ 'DiagnosticUnderlineHint', 'DiffAdd', 'DiffChange', 'DiffDelete', 'DiffText', 'Folded',
      \ 'GitSignAdd', 'GitSignChange', 'GitSignDelete', 'GitBlame', 'ConflictMarker',
      \ ]
let s:syntax = [
      \ 'Comment', 'Constant', 'String', 'Character', 'Number', 'Boolean', 'Float',
      \ 'Identifier', 'Function', 'Statement', 'Conditional', 'Repeat', 'Label', 'Operator',
      \ 'Keyword', 'Exception', 'PreProc', 'Include', 'Define', 'Macro', 'PreCondit', 'Type',
      \ 'StorageClass', 'Structure', 'Typedef', 'Special', 'SpecialChar', 'Tag', 'Delimiter',
      \ 'SpecialComment', 'Debug', 'Underlined', 'Ignore', 'Error', 'Todo', 'Added', 'Changed',
      \ 'Removed',
      \ ]

" Vim's GUI attributes, as guru's style fields. Vim's GUI draws standout as reverse.
let s:attributes = {
      \ 'bold': 'bold', 'italic': 'italic', 'underline': 'underline',
      \ 'undercurl': 'undercurl', 'underdouble': 'underline', 'underdotted': 'underline',
      \ 'underdashed': 'underline', 'strikethrough': 'strikethrough', 'reverse': 'reverse',
      \ 'inverse': 'reverse', 'standout': 'reverse',
      \ }
" The order guru's themes give the fields in.
let s:fields = ['fg', 'bg', 'bold', 'italic', 'underline', 'undercurl', 'strikethrough',
      \ 'reverse']

" guru's groups that Vim does not have, and the groups Vim draws their text with.
let s:drawn_as = {'Whitespace': 'SpecialKey'}

let s:errors = []

" A color of group `name`, `what` being fg or bg, as #rrggbb.
function! s:Color(name, what) abort
  let color = synIDattr(hlID(a:name), a:what . '#', 'gui')
  if color !~? '^#\x\{6}$'
    call add(s:errors, printf('%s: %s: cannot resolve gui%s %s', g:colors_name, a:name,
          \ a:what, string(color)))
    return ''
  endif
  return tolower(color)
endfunction

" The style of group `name` as a TOML inline table, or '' if Vim does not have the group.
function! s:Style(name) abort
  let found = hlget(a:name)
  if empty(found)
    return has_key(s:drawn_as, a:name) && !empty(hlget(s:drawn_as[a:name]))
          \ ? printf('{ link = "%s" }', s:drawn_as[a:name]) : ''
  endif
  let group = found[0]
  if has_key(group, 'linksto')
    return printf('{ link = "%s" }', group.linksto)
  endif
  let style = {}
  for what in ['fg', 'bg']
    if has_key(group, 'gui' . what)
      let color = s:Color(a:name, what)
      if color !=# ''
        let style[what] = printf('"%s"', color)
      endif
    endif
  endfor
  for [attribute, on] in items(get(group, 'gui', {}))
    if !on || attribute ==# 'nocombine'
      continue
    endif
    if !has_key(s:attributes, attribute)
      call add(s:errors, printf('%s: %s: unknown attribute %s', g:colors_name, a:name,
            \ attribute))
      continue
    endif
    let style[s:attributes[attribute]] = 'true'
  endfor
  let fields = map(filter(copy(s:fields), 'has_key(style, v:val)'),
        \ 'v:val . " = " . style[v:val]')
  return empty(fields) ? '{}' : '{ ' . join(fields, ', ') . ' }'
endfunction

" The [groups] lines of the current highlighting: guru's groups, Vim's syntax groups, and
" the groups they link to, each once.
function! s:Groups() abort
  let lines = ['[groups]', '# Screen elements.']
  let done = {}
  let targets = []
  for [heading, names] in [['', s:screen], ['# Syntax.', s:syntax]]
    if heading !=# ''
      call extend(lines, ['', heading])
    endif
    for name in names
      let style = s:Style(name)
      let done[name] = 1
      if style !=# ''
        call add(lines, name . ' = ' . style)
        call add(targets, matchstr(style, '^{ link = "\zs[^"]*\ze" }$'))
      endif
    endfor
  endfor
  let linked = []
  while !empty(targets)
    let name = remove(targets, 0)
    if name ==# '' || has_key(done, name)
      continue
    endif
    let done[name] = 1
    let style = s:Style(name)
    if style !=# ''
      call add(linked, name . ' = ' . style)
      call add(targets, matchstr(style, '^{ link = "\zs[^"]*\ze" }$'))
    endif
  endwhile
  if !empty(linked)
    call extend(lines, ['', '# Groups linked to.'] + linked)
  endif
  return lines
endfunction

" Loads `scheme` with 'background' set to `background`, and returns the 'background' it
" leaves.
function! s:Load(scheme, background) abort
  " Without a scheme's name, setting 'background' does not load that scheme again.
  unlet! g:colors_name
  execute 'set background=' . a:background
  if a:scheme ==# 'default'
    " default.vim sets 'background' back to its default (`set bg&`); these are its other
    " commands.
    hi clear Normal
    hi clear
    syntax reset
    let g:colors_name = 'default'
  else
    execute 'colorscheme ' . a:scheme
  endif
  return &background
endfunction

" The leading comment lines of a scheme's file, without their `"`.
function! s:Header(scheme) abort
  let header = []
  for line in readfile($VIMRUNTIME . '/colors/' . a:scheme . '.vim')
    if line !~# '^"'
      break
    endif
    call add(header, substitute(line, '^"\s\?', '', ''))
  endfor
  return header
endfunction

" Vim's version, with its highest patch: 9.1.2141.
function! s:Version() abort
  let patches = matchstr(execute('version'), 'Included patches: \zs[0-9, -]*')
  let last = matchstr(patches, '\d\+\s*$')
  return printf('%d.%d.%s', v:version / 100, v:version % 100, trim(last))
endfunction

function! s:Write(theme, scheme, background, header, groups) abort
  let shade = a:background ==# '' ? '' : ', ' . a:background . ' version,'
  let lines = [
        \ printf("# Vim's `%s` color scheme%s as a guru theme: `:colorscheme %s`.",
        \        a:scheme, shade, a:theme),
        \ printf('# Made from colors/%s.vim of Vim %s by generate.vim in this directory;',
        \        a:scheme, s:Version()),
        \ '# run it again rather than editing this file. Distributed under the Vim license,',
        \ "# in LICENSE in this directory. See `:help vim-themes`. The scheme's header:",
        \ '#',
        \ ]
  call extend(lines, map(copy(a:header), 'v:val ==# "" ? "#" : "# " . v:val'))
  call extend(lines, [''] + a:groups)
  call writefile(lines, s:dir . '/' . a:theme . '.toml')
endfunction

function! s:Main() abort
  set runtimepath=$VIMRUNTIME
  set t_Co=256
  set termguicolors
  syntax on
  let made = []
  for path in sort(glob($VIMRUNTIME . '/colors/*.vim', 0, 1))
    let scheme = fnamemodify(path, ':t:r')
    let name = scheme ==# 'default' ? 'vim' : scheme
    let header = s:Header(scheme)
    let dark_background = s:Load(scheme, 'dark')
    let dark = s:Groups()
    let light_background = s:Load(scheme, 'light')
    let light = s:Groups()
    if dark_background ==# 'dark' && light_background ==# 'light' && dark != light
      call s:Write(name, scheme, 'dark', header, dark)
      call s:Write(name . '-light', scheme, 'light', header, light)
      call extend(made, [name, name . '-light'])
    else
      call s:Write(name, scheme, '', header, dark)
      call add(made, name)
    endif
  endfor
  let log = ['Themes: ' . join(made)]
  for file in glob(s:dir . '/*.toml', 0, 1)
    if index(made, fnamemodify(file, ':t:r')) < 0
      call add(log, 'No scheme makes ' . fnamemodify(file, ':t') . ' any longer.')
    endif
  endfor
  call writefile(log + s:errors, '/dev/stdout')
  if !empty(s:errors)
    cquit
  endif
endfunction

call s:Main()
qall!
