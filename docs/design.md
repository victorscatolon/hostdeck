# Design

The metaphor is the deck: hosts on cards, with the actions always in the same place. The panel is calm and dense; colour
appears when it means something. The values are in `src/styles/tokens.css` and AA contrast is checked in
`src/test/tokens.test.ts`.

## Colour

| Token | Light | Dark | Use |
|---|---|---|---|
| `bg` | `#f5f8f8` | `#0f1516` | Work area |
| `panel` | `#ebf0f0` | `#141c1d` | Side, tab and status bars, footers |
| `raised` | `#ffffff` | `#1a2425` | Cards, fields, menus |
| `hover` | `#dfe7e7` | `#233031` | Pointer over an item, neutral selection |
| `line` | `#d0dada` | `#29383a` | Decorative dividers |
| `edge` | `#76878a` | `#647a7d` | Outline of controls (3:1) |
| `text` | `#152022` | `#e2eaea` | Main text |
| `muted` | `#435356` | `#a5b5b7` | Secondary text |
| `faint` | `#55666a` | `#84989b` | Metadata, still at 4.5:1 |
| `accent` | `#0a6e61` | `#4dbdab` | Main action, focus, selection, connected |
| `danger` | `#b0261f` | `#f08279` | Error and destructive action |
| `prod-mark` | `#d98a12` | `#d98a12` | Production |

- Teal is the only accent colour. Red only for danger; amber only for production.
- Production has three marks: a striped band at the top of the card, tab and pane, a `PROD` badge and a block in the status
  bar. The stripe makes it recognisable without telling colours apart.
- The seven tag colours (`tag-*`) are the user's choice and never indicate state.
- `syn-*` colours code, in the editor and in SQL.

## Typography

IBM Plex Sans in the UI and JetBrains Mono for code, addresses and paths. Both are embedded.

| Token | Size/line | Use |
|---|---|---|
| `2xs` | 11/14 | Badges, permissions |
| `xs` | 12/16 | Metadata, hints |
| `sm` | 13/18 | UI default |
| `base` | 14/20 | Dialog and section titles |
| `lg`, `xl` | 17/24, 22/28 | Vault screens |

## Shape and space

- Radii: 3 px on badges, 5 px on controls, 8 px on dialogs. 4 px step.
- Heights: 28 px on controls, 24 to 28 px on list rows, 34 px on tab and tool bars, 26 px on the status bar.
- Separation by line and tone. The shadow (`--shadow`) only exists in menus and dialogs. No cards inside cards, no glass
  effects or decorative gradients, and no emojis as icons. The icons are Lucide; the only exception are
  the logos of operating systems and databases, on a tile of the brand's colour (`BrandIcon.vue`).

## Behaviour

- Visible 2 px focus in `accent` on every control. Dialogs focus the first field or the safe action.
- Every action has to be reachable from the keyboard. Shortcuts are configurable; the defaults are in `src/stores/keymap.ts`.
- Short, functional motion, only with `transform` and `opacity`; `prefers-reduced-motion` removes it.
- Every empty, waiting and error state is designed. The error says what happened and what to do, by `ErrorCode`, with the
  technical message apart.
- An irreversible action asks for confirmation. Destructive SQL requires typing the object's name or, for a statement that
  could not be analysed, its first keyword.
- New text goes into `src/i18n/en.ts` and `pt-BR.ts`; a test checks parity. English is the default language.
