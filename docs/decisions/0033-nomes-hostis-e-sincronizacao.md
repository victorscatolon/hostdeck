# 0033. Nomes hostis e sincronização de pastas

**Decisão.**
- Itens de listagem com `/`, NUL, `.` ou `..` são descartados. No Windows, caracteres inválidos, nomes de
  dispositivo e ponto ou espaço finais viram `%XX`; nomes que só diferem em maiúsculas ganham número.
- Destinos com `..`, fluxo alternativo do NTFS ou caminho relativo são recusados.
- A comparação falha se qualquer pasta não puder ser lida: tratá-la como vazia levaria a exclusões.
- Em `Mirror`, qualquer diferença copia a origem. `Conflict` por mesmo horário e tamanhos diferentes só existe
  em `Both`.
- A prévia lista cada item a excluir. Antes de excluir, confere que a origem continua sem ele e que o destino é
  o mesmo da prévia. Pastas só saem se vazias, então o que surgiu depois é mantido.
