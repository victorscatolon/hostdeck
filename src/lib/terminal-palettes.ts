/**
 * Colours of the fixed terminal themes: id, name and, in this order, background, foreground, cursor, selection, the 8 ANSI
 * colours and the 8 bright ones. All but the Hacker ones come from https://github.com/mbadolato/iTerm2-Color-Schemes (MIT),
 * which collects the palettes published by the author of each theme.
 */
export const PALETTES: readonly (readonly [id: string, name: string, colors: string])[] = [
  ["flexoki-dark", "Flexoki Dark", "100f0f cecdc3 cecdc3 403e3c 100f0f d14d41 879a39 d0a215 4385be ce5d97 3aa99f 878580 575653 af3029 66800b ad8301 205ea6 a02f6f 24837b cecdc3"],
  ["flexoki-light", "Flexoki Light", "fffcf0 100f0f 100f0f cecdc3 100f0f af3029 66800b ad8301 205ea6 a02f6f 24837b 6f6e69 b7b5ac d14d41 879a39 d0a215 4385be ce5d97 3aa99f cecdc3"],
  ["kanagawa-wave", "Kanagawa Wave", "1f1f28 dcd7ba dcd7ba dcd7ba 090618 c34043 76946a c0a36e 7e9cd8 957fb8 6a9589 c8c093 727169 e82424 98bb6c e6c384 7fb4ca 938aa9 7aa89f dcd7ba"],
  ["kanagawa-dragon", "Kanagawa Dragon", "181616 c5c9c5 c8c093 c5c9c5 0d0c0c c4746e 8a9a7b c4b28a 8ba4b0 a292a3 8ea4a2 c8c093 a6a69c e46876 87a987 e6c384 7fb4ca 938aa9 7aa89f c5c9c5"],
  ["kanagawa-lotus", "Kanagawa Lotus", "f2ecbc 545464 43436c 545464 1f1f28 c84053 6f894e 77713f 4d699b b35b79 597b75 545464 8a8980 d7474b 6e915f 836f4a 6693bf 624c83 5e857a 43436c"],
  ["hacker-blue", "Hacker Blue", "00020f 10b3ff 10b3ff 073b66 0b2a42 1682bb 10b3ff 7fd6ff 1682bb 10b3ff 7fd6ff 10b3ff 1682bb 10b3ff 7fd6ff 7fd6ff 10b3ff 7fd6ff 7fd6ff 7fd6ff"],
  ["hacker-green", "Hacker Green", "000f02 1fd01f 1fd01f 0b4a12 0c3310 1a9c22 1fd01f 8cf58c 1a9c22 1fd01f 8cf58c 1fd01f 1a9c22 1fd01f 8cf58c 8cf58c 1fd01f 8cf58c 8cf58c 8cf58c"],
  ["hacker-red", "Hacker Red", "140000 f03b3b f03b3b 5a0f0f 3a0c0c c23030 f03b3b ff9a8f c23030 f03b3b ff9a8f f03b3b c23030 f03b3b ff9a8f ff9a8f f03b3b ff9a8f ff9a8f ff9a8f"],
  ["everforest-dark", "Everforest Dark", "232a2e d3c6aa e69875 543a48 7a8478 e67e80 a7c080 dbbc7f 7fbbb3 d699b6 83c092 f2efdf a6b0a0 f85552 8da101 dfa000 3a94c5 df69ba 35a77c fffbef"],
  ["everforest-light", "Everforest Light", "efebd4 5c6a72 f57d26 eaedc8 7a8478 e67e80 9ab373 c1a266 7fbbb3 d699b6 83c092 b2af9f a6b0a0 f85552 8da101 dfa000 3a94c5 df69ba 35a77c fffbef"],
  ["night-owl", "Night Owl", "011627 d6deeb 7e57c2 5f7e97 011627 ef5350 22da6e addb67 82aaff c792ea 21c7a8 ffffff 575656 ef5350 22da6e ffeb95 82aaff c792ea 7fdbca ffffff"],
  ["dracula", "Dracula", "282a36 f8f8f2 f8f8f2 44475a 21222c ff5555 50fa7b f1fa8c bd93f9 ff79c6 8be9fd f8f8f2 6272a4 ff6e6e 69ff94 ffffa5 d6acff ff92df a4ffff ffffff"],
  ["nord", "Nord", "2e3440 d8dee9 eceff4 eceff4 3b4252 bf616a a3be8c ebcb8b 81a1c1 b48ead 88c0d0 e5e9f0 596377 bf616a a3be8c ebcb8b 81a1c1 b48ead 8fbcbb eceff4"],
  ["tokyo-night", "Tokyo Night", "1a1b26 c0caf5 c0caf5 283457 15161e f7768e 9ece6a e0af68 7aa2f7 bb9af7 7dcfff a9b1d6 414868 ff899d 9fe044 faba4a 8db0ff c7a9ff a4daff c0caf5"],
  ["catppuccin-mocha", "Catppuccin Mocha", "1e1e2e cdd6f4 f5e0dc f5e0dc 45475a f38ba8 a6e3a1 f9e2af 89b4fa f5c2e7 94e2d5 bac2de 585b70 f7aec2 c2ecbf fcd682 aeccfc f398da b1eae1 a6adc8"],
  ["catppuccin-latte", "Catppuccin Latte", "eff1f5 4c4f69 dc8a78 dc8a78 bcc0cc d20f39 40a02b df8e1d 1e66f5 ea76cb 179299 5c5f77 acb0be e7103f 46b02f e49931 3878f6 ef95d7 19a1a8 6c6f85"],
  ["gruvbox-dark", "Gruvbox Dark", "282828 ebdbb2 ebdbb2 665c54 282828 cc241d 98971a d79921 458588 b16286 689d6a a89984 928374 fb4934 b8bb26 fabd2f 83a598 d3869b 8ec07c ebdbb2"],
  ["gruvbox-light", "Gruvbox Light", "fbf1c7 3c3836 3c3836 3c3836 fbf1c7 cc241d 98971a d79921 458588 b16286 689d6a 7c6f64 928374 9d0006 79740e b57614 076678 8f3f71 427b58 3c3836"],
  ["one-dark", "One Dark", "21252b abb2bf 528bff 323844 21252b e06c75 98c379 e5c07b 61afef c678dd 56b6c2 abb2bf 767676 e06c75 98c379 e5c07b 61afef c678dd 56b6c2 abb2bf"],
  ["one-light", "One Light", "fafafa 383a42 526fff d0dffc 000000 de3e35 3f953a d2b67c 2f5af3 950095 0184bc bbbbbb 000000 de3e35 3f953a d2b67c 2f5af3 a00095 0184bc ffffff"],
  ["solarized-dark", "Solarized Dark", "002b36 839496 839496 073642 073642 dc322f 859900 b58900 268bd2 d33682 2aa198 eee8d5 335e69 cb4b16 586e75 657b83 839496 6c71c4 93a1a1 fdf6e3"],
  ["solarized-light", "Solarized Light", "fdf6e3 657b83 657b83 eee8d5 073642 dc322f 859900 b58900 268bd2 d33682 2aa198 bbb5a2 002b36 cb4b16 586e75 657b83 839496 6c71c4 93a1a1 fdf6e3"],
  ["monokai", "Monokai", "272822 fdfff1 c0c1b5 57584f 272822 f92672 a6e22e e6db74 fd971f ae81ff 66d9ef fdfff1 6e7066 f92672 a6e22e e6db74 fd971f ae81ff 66d9ef fdfff1"],
  ["rose-pine", "Rosé Pine", "191724 e0def4 e0def4 403d52 26233a eb6f92 31748f f6c177 9ccfd8 c4a7e7 ebbcba e0def4 6e6a86 eb6f92 31748f f6c177 9ccfd8 c4a7e7 ebbcba e0def4"],
  ["rose-pine-dawn", "Rosé Pine Dawn", "faf4ed 575279 575279 dfdad9 f2e9e1 b4637a 286983 ea9d34 56949f 907aa9 d7827e 575279 9893a5 b4637a 286983 ea9d34 56949f 907aa9 d7827e 575279"],
  ["github-dark", "GitHub Dark", "101216 8b949e c9d1d9 3b5070 000000 f78166 56d364 e3b341 6ca4f8 db61a2 2b7489 ffffff 4d4d4d f78166 56d364 e3b341 6ca4f8 db61a2 2b7489 ffffff"],
  ["ayu-mirage", "Ayu Mirage", "1f2430 cccac2 ffcc66 409fff 171b24 ed8274 87d96c facc6e 6dcbfa dabafa 90e1c6 c7c7c7 686868 f28779 d5ff80 ffd173 73d0ff dfbfff 95e6cb ffffff"],
];
