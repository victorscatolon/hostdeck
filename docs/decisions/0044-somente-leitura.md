# 0044: Somente leitura em duas camadas

**Contexto.** Os modos de leitura dos servidores podem ser desligados por um `SET` ou por uma função.

**Decisões**
- Antes de enviar, só passa o que está em uma lista de instruções de leitura.
- A sessão é aberta em modo de leitura e ele é reafirmado antes de cada instrução. Assim, uma função que o desligue não
  afeta a instrução seguinte, e na mesma transação o servidor recusa a troca.
- No SQLite o arquivo é aberto como somente leitura.

**Consequência.** Uma ou duas idas a mais ao servidor por instrução. É uma proteção contra engano: contra um usuário mal
intencionado, a garantia são os privilégios da conta no banco.
