# Design

A metáfora é o deck: hosts em cartões, com as ações sempre no mesmo lugar. O painel é calmo e denso; a cor aparece
quando significa algo. Os valores estão em `src/styles/tokens.css` e o contraste AA é conferido em
`src/test/tokens.test.ts`.

## Cor

| Token | Claro | Escuro | Uso |
|---|---|---|---|
| `bg` | `#f5f8f8` | `#0f1516` | Área de trabalho |
| `panel` | `#ebf0f0` | `#141c1d` | Barras lateral, de abas e de status, rodapés |
| `raised` | `#ffffff` | `#1a2425` | Cartões, campos, menus |
| `hover` | `#dfe7e7` | `#233031` | Ponteiro sobre item, seleção neutra |
| `line` | `#d0dada` | `#29383a` | Divisórias decorativas |
| `edge` | `#76878a` | `#647a7d` | Contorno de controles (3:1) |
| `text` | `#152022` | `#e2eaea` | Texto principal |
| `muted` | `#435356` | `#a5b5b7` | Texto secundário |
| `faint` | `#55666a` | `#84989b` | Metadados, ainda em 4,5:1 |
| `accent` | `#0a6e61` | `#4dbdab` | Ação principal, foco, seleção, conectado |
| `danger` | `#b0261f` | `#f08279` | Erro e ação destrutiva |
| `prod-mark` | `#d98a12` | `#d98a12` | Produção |

- Verde-azulado é a única cor de destaque. Vermelho só para perigo; âmbar só para produção.
- Produção tem três marcas: faixa listrada no topo do cartão, da aba e do painel, selo `PROD` e bloco na barra de status.
  A listra permite reconhecê-la sem distinguir cores.
- As sete cores de tag (`tag-*`) são escolha do usuário e nunca indicam estado.
- `syn-*` colore código, no editor e no SQL.

## Tipografia

IBM Plex Sans na interface e JetBrains Mono em código, endereços e caminhos. As duas vão embutidas.

| Token | Tamanho/linha | Uso |
|---|---|---|
| `2xs` | 11/14 | Selos, permissões |
| `xs` | 12/16 | Metadados, dicas |
| `sm` | 13/18 | Padrão da interface |
| `base` | 14/20 | Título de diálogo e de seção |
| `lg`, `xl` | 17/24, 22/28 | Telas do cofre |

## Forma e espaço

- Raios: 3 px em selos, 5 px em controles, 8 px em diálogos. Passo de 4 px.
- Alturas: 28 px em controles, 24 a 26 px em linhas de lista, 34 px em barras.
- Separação por linha e tom. A sombra (`--shadow`) só existe em menus e diálogos. Sem cartão dentro de cartão.

## Comportamento

- Foco visível de 2 px em `accent` em todo controle. Diálogos focam o primeiro campo ou a ação segura.
- Movimento curto e funcional; `prefers-reduced-motion` o remove.
- Todo vazio, espera e erro é desenhado. O erro diz o que houve e o que fazer, por `ErrorCode`, com a mensagem técnica
  à parte.
- Ação irreversível pede confirmação. SQL destrutivo exige digitar o nome do objeto.
- Texto novo entra em `src/i18n/pt-BR.ts` e `en.ts`; um teste confere a paridade.
