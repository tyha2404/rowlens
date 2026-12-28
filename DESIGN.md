# Design: Rowlens

Rowlens belongs to a black and gold family of apps with Màu Phim and Redmine Logtime. The palette comes from Màu Phim's
`DESIGN.md`; here it lives in `crates/rowlens-app/assets/theme.json`, loaded by `crates/rowlens-app/src/theme.rs`.

## Colors shared by the family (dark theme)

| Role | Color | Theme keys |
| --- | --- | --- |
| Outer black: side bar, tab bar, title and status bars | `#0e0e0e` | `sidebar`, `tab_bar`, `title_bar`, `status_bar` |
| Work surface: editor and grid | `#1a1a1a` | `background`, `table`, `editor.background` |
| Popovers and dialogs | `#2a2a2a` | `popover`, `muted` |
| Dividers | `#3d3d3d` | `border` |
| Text, focused border | `#f2f2f2` | `foreground`, `ring` |
| Gold | `#ffd21f` | `primary`, `link`, active rows |
| Gold, hovered | `#ffe173` | `primary.hover` |
| Text on gold | `#161300` | `primary.foreground` |

## Rules

- Gold is for the selection, the main action and links, not decoration. Primary key icons are gold too, as keys usually
  are in database tools.
- Grounds are neutral gray (R = G = B), layered by lightness.
- Warnings and Staging are orange (`#ffa940`), so they are not read as gold.
- The light theme keeps the pair the other way round: black buttons with gold text. Gold is never text on white.
- Controls have an 8px radius, dialogs 12px.
- Text has a contrast of at least 4.5:1 in both themes; a test in `theme.rs` checks it.

## Specific to Rowlens

SQL syntax colors, database logos and object icons keep their own colors, because those carry meaning. Labels use the
editor's JetBrains Mono NL unless the user picks another UI font.
