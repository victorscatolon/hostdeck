# 0030. SFTP sobre `RawSftpSession`, com nomes em bytes

**Contexto.** O `SftpSession` do `russh-sftp` esconde a ordem dos pedidos, o tamanho dos blocos e o
fechamento dos handles. Nomes POSIX são bytes, mas `FileEntry` usa `String`.

**Decisão.** Usar `RawSftpSession` 4.x direto. A feature `raw-string` fica ligada, e cada byte que não é UTF-8
vira um caractere de uso privado (U+EF80 a U+EFFF), de forma reversível. Cada host tem uma sessão para
navegação e até quatro para transferências; se o servidor recusar mais canais, as existentes são divididas.

**Consequência.** Arquivos com nome inválido em UTF-8 podem ser abertos, copiados e excluídos. O Cargo unifica
features: em builds do workspace, `SftpString` é um tipo próprio também para os outros crates, que devem
usar `&str` na entrada e `to_string()` na saída.
