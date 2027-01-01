" Makes guru themes of Vim's color schemes: one TOML file in this directory for each scheme
" in $VIMRUNTIME/colors, and a second one for a scheme with a light and a dark version, with
" LICENSE, the Vim license's text from $VIMRUNTIME/doc/uganda.txt.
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
" Only Vim's own runtime files are used: 'runtimepath' is $VIMRUNTIME alone, and 'packpath'
" is empty, so that no plugin or package of the user's takes part. Each scheme file is
" sourced by its path, as :colorscheme sources the file it finds (there are no ColorScheme
" autocommands). A scheme whose file name is not a theme name guru takes (letters, digits,
" `_`, `-`, and `.`, not first) is refused before it is loaded.
"
" The run prints Vim's version, then the themes it made and the theme files that no scheme
" makes any longer. If any scheme fails, it prints the errors instead, writes no file, and
" exits with an error code; an error outside any scheme, such as a missing colors directory,
" stops it with its message and an error code.
"
" Variables set before the script runs (with --cmd) change what it does; the tests in
" tests/vim_themes.rs use them:
"
"   g:themes_source     a runtime directory whose colors/*.vim are made into themes
"                       (default: $VIMRUNTIME)
"   g:themes_output     the directory the themes and LICENSE are written to (default: this
"                       script's directory)
"   g:themes_self_test  when set, checks the script's own functions and writes nothing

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

" guru's own themes, in runtime/themes/, which no scheme may replace.
let s:reserved = ['ansi', 'dark', 'light']

" The scheme being made into a theme, for error messages, and the errors found so far.
let s:current = ''
let s:errors = []

function! s:Error(message) abort
  call add(s:errors, s:current . ': ' . a:message)
endfunction

" Returns 1 if `name` can name a guru theme, as is_theme_name in src/core/editor/syntax.rs
" checks.
function! s:IsThemeName(name) abort
  return a:name =~# '^[A-Za-z0-9_-][A-Za-z0-9._-]*$'
endfunction

" `text` as a TOML basic string.
function! s:String(text) abort
  return '"' . escape(a:text, '\"') . '"'
endfunction

" `name` as a TOML key: bare when TOML allows it, else quoted, as a group named `Foo.Bar`
" would otherwise be a table.
function! s:Key(name) abort
  return a:name =~# '^[A-Za-z0-9_-]\+$' ? a:name : s:String(a:name)
endfunction

" `text` as a TOML comment line: TOML allows no control characters there but the tab.
function! s:Comment(text) abort
  let text = substitute(a:text, '[\x01-\x08\x0a-\x1f\x7f]', '', 'g')
  return text ==# '' ? '#' : '# ' . text
endfunction

" A color of group `name`, `what` being fg or bg, as #rrggbb.
function! s:Color(name, what) abort
  let color = synIDattr(hlID(a:name), a:what . '#', 'gui')
  if color !~? '^#\x\{6}$'
    call s:Error(printf('%s: cannot resolve gui%s %s', a:name, a:what, string(color)))
    return ''
  endif
  return tolower(color)
endfunction

" Group `name` as Vim has it: {} if Vim does not have it, else {'link': group} or
" {'fields': [[field, TOML value], ...]}.
function! s:Group(name) abort
  let found = hlget(a:name)
  if empty(found)
    let drawn_as = get(s:drawn_as, a:name, '')
    return drawn_as !=# '' && !empty(hlget(drawn_as)) ? {'link': drawn_as} : {}
  endif
  let group = found[0]
  if has_key(group, 'linksto')
    return {'link': group.linksto}
  endif
  let style = {}
  for what in ['fg', 'bg']
    if has_key(group, 'gui' . what)
      let color = s:Color(a:name, what)
      if color !=# ''
        let style[what] = s:String(color)
      endif
    endif
  endfor
  for [attribute, on] in items(get(group, 'gui', {}))
    if !on || attribute ==# 'nocombine'
      continue
    endif
    if !has_key(s:attributes, attribute)
      call s:Error(printf('%s: unknown attribute %s', a:name, attribute))
      continue
    endif
    let style[s:attributes[attribute]] = 'true'
  endfor
  return {'fields': map(filter(copy(s:fields), 'has_key(style, v:val)'),
        \ '[v:val, style[v:val]]')}
endfunction

" The line of group `name` in [groups].
function! s:Line(name, group) abort
  if has_key(a:group, 'link')
    let style = '{ link = ' . s:String(a:group.link) . ' }'
  elseif empty(a:group.fields)
    let style = '{}'
  else
    let style = '{ ' . join(map(copy(a:group.fields), 'v:val[0] . " = " . v:val[1]'), ', ')
          \ . ' }'
  endif
  return s:Key(a:name) . ' = ' . style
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
      let group = s:Group(name)
      let done[name] = 1
      if !empty(group)
        call add(lines, s:Line(name, group))
        call add(targets, get(group, 'link', ''))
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
    let group = s:Group(name)
    if !empty(group)
      call add(linked, s:Line(name, group))
      call add(targets, get(group, 'link', ''))
    endif
  endwhile
  if !empty(linked)
    call extend(lines, ['', '# Groups linked to.'] + linked)
  endif
  return lines
endfunction

" Loads the scheme file `path` with 'background' set to `background`, and returns the
" 'background' it leaves.
function! s:Load(path, background) abort
  " Without a scheme's name, setting 'background' does not load that scheme again.
  unlet! g:colors_name
  let &background = a:background
  if fnamemodify(a:path, ':t:r') ==# 'default'
    " default.vim sets 'background' back to its default (`set bg&`); these are its other
    " commands.
    hi clear Normal
    hi clear
    syntax reset
    let g:colors_name = 'default'
  else
    " The file itself, where :colorscheme would look for its name in 'runtimepath', whose
    " entries are wildcards.
    execute 'source ' . fnameescape(a:path)
  endif
  return &background
endfunction

" The leading comment lines of the scheme file `path`, without their `"`.
function! s:Header(path) abort
  let header = []
  for line in readfile(a:path)
    if line !~# '^"'
      break
    endif
    call add(header, substitute(line, '^"\s\?', '', ''))
  endfor
  return header
endfunction

" The highest patch in the output of :version, or 0 when it lists none. The list of patches
" can go on over several lines.
function! s:HighestPatch(version_output) abort
  let lines = split(a:version_output, "\n")
  let first = match(lines, '^Included patches:')
  if first < 0
    return 0
  endif
  let text = matchstr(lines[first], '^Included patches:\zs.*')
  let next = first + 1
  while next < len(lines) && lines[next] =~# '^\s*\d[0-9, -]*$'
    let text .= ',' . lines[next]
    let next += 1
  endwhile
  let patches = map(filter(split(text, '[^0-9]\+'), 'v:val !=# ""'), 'str2nr(v:val)')
  return empty(patches) ? 0 : max(patches)
endfunction

" Vim's version, with its highest patch: 9.1.2141.
function! s:Version() abort
  return printf('%d.%d.%d', v:version / 100, v:version % 100,
        \ s:HighestPatch(execute('version')))
endfunction

" The Vim license's text, as uganda.txt marks it.
function! s:License() abort
  let lines = readfile($VIMRUNTIME . '/doc/uganda.txt')
  let first = index(lines, '=== begin of license ===')
  let last = index(lines, '=== end of license ===')
  if first < 0 || last < first
    let s:current = 'uganda.txt'
    call s:Error('cannot find the license between its markers')
    return []
  endif
  return lines[first : last]
endfunction

" The lines of a theme file.
function! s:Theme(theme, scheme, background, header, groups) abort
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
  call extend(lines, map(copy(a:header), 's:Comment(v:val)'))
  return lines + [''] + a:groups
endfunction

" The themes of the scheme file `path`, as [[theme, lines], ...].
function! s:Themes(path) abort
  let scheme = fnamemodify(a:path, ':t:r')
  let s:current = scheme
  if !s:IsThemeName(scheme)
    call s:Error('not a theme name guru takes; the scheme is left out')
    return []
  endif
  let name = scheme ==# 'default' ? 'vim' : scheme
  let header = s:Header(a:path)
  let dark_background = s:Load(a:path, 'dark')
  let dark = s:Groups()
  let light_background = s:Load(a:path, 'light')
  let light = s:Groups()
  if dark_background ==# 'dark' && light_background ==# 'light' && dark != light
    return [[name, s:Theme(name, scheme, 'dark', header, dark)],
          \ [name . '-light', s:Theme(name . '-light', scheme, 'light', header, light)]]
  endif
  return [[name, s:Theme(name, scheme, '', header, dark)]]
endfunction

" Writes `lines` to standard output, after what is there.
function! s:Print(lines) abort
  call writefile(a:lines, '/dev/stdout', 'a')
endfunction

function! s:Main() abort
  call s:Print(['Vim ' . s:Version()])
  let source = get(g:, 'themes_source', $VIMRUNTIME)
  let output = get(g:, 'themes_output', s:dir)
  let &runtimepath = escape($VIMRUNTIME, '\,')
  let &packpath = ''
  set t_Co=256
  set termguicolors
  syntax on
  let themes = {}
  " readdir(), unlike glob(), takes no character of the directory's name as a wildcard.
  let colors = source . '/colors'
  let paths = map(readdir(colors, {name -> name =~# '\.vim$'}), {_, name -> colors . '/' . name})
  for path in sort(paths)
    try
      let made = s:Themes(path)
    catch
      call s:Error(v:exception)
      continue
    endtry
    for [theme, lines] in made
      if index(s:reserved, theme) >= 0
        call s:Error('makes the theme ' . theme . ', one of guru''s own')
      elseif has_key(themes, theme)
        call s:Error('makes the theme ' . theme . ', which another scheme makes too')
      endif
      let themes[theme] = lines
    endfor
  endfor
  let license = s:License()
  if !empty(s:errors)
    call s:Print(['No theme was written.'] + s:errors)
    cquit
  endif
  for [theme, lines] in items(themes)
    call writefile(lines, output . '/' . theme . '.toml')
  endfor
  call writefile(license, output . '/LICENSE')
  let log = ['Themes: ' . join(sort(keys(themes)))]
  for file in readdir(output, {name -> name =~# '\.toml$'})
    if !has_key(themes, fnamemodify(file, ':r'))
      call add(log, 'No scheme makes ' . file . ' any longer.')
    endif
  endfor
  call s:Print(log)
endfunction

" Checks the functions that need no scheme loaded; failures go to standard output.
function! s:SelfTest() abort
  call assert_true(s:IsThemeName('desert'))
  call assert_true(s:IsThemeName('retrobox-light'))
  call assert_true(s:IsThemeName('a.b_c'))
  for name in ['', '.hidden', 'a b', 'a|b', "a'b", 'a/b', 'a"b']
    call assert_false(s:IsThemeName(name), name)
  endfor
  call assert_equal('"Back\\slash"', s:String('Back\slash'))
  call assert_equal('"say \"hi\""', s:String('say "hi"'))
  call assert_equal('Normal', s:Key('Normal'))
  call assert_equal('A-b_9', s:Key('A-b_9'))
  call assert_equal('"Foo.Bar"', s:Key('Foo.Bar'))
  call assert_equal('"@capture"', s:Key('@capture'))
  call assert_equal("# Name:\tx", s:Comment("Name:\tx"))
  call assert_equal('# red[31m', s:Comment("red\e[31m"))
  call assert_equal('#', s:Comment(''))
  call assert_equal(2141, s:HighestPatch("VIM 9.1\nIncluded patches: 1-948, 950-2141\nx"))
  call assert_equal(7, s:HighestPatch("Included patches: 1-5\n  6-7\nCompiled by me"))
  call assert_equal(0, s:HighestPatch("VIM - Vi IMproved 9.1\nCompiled by me"))
  call assert_equal(0, s:HighestPatch("Included patches:\nHuge version"))
  call assert_equal('X = { link = "Back\\slash" }', s:Line('X', {'link': 'Back\slash'}))
  call assert_equal('"Foo.Bar" = {}', s:Line('Foo.Bar', {'fields': []}))
  call assert_equal('X = { fg = "#000000", bold = true }',
        \ s:Line('X', {'fields': [['fg', '"#000000"'], ['bold', 'true']]}))
  call s:Print(v:errors)
  if !empty(v:errors)
    cquit
  endif
endfunction

" An error outside a scheme, such as a missing colors directory, stops the run with an error
" code and its message.
try
  if get(g:, 'themes_self_test', 0)
    call s:SelfTest()
  else
    call s:Main()
  endif
catch
  call s:Print(['generate.vim: ' . v:exception])
  cquit
endtry
qall!
