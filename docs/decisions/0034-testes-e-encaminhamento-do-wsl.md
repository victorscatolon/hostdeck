# 0034. O encaminhamento de localhost do WSL trava em tráfego bidirecional

**Contexto.** No Windows, a cópia remoto para remoto congelava contra o contêiner em `127.0.0.1:42022`. O mesmo
ocorreu com um teste só de `russh` e `russh-sftp`. Todas as filas do servidor estavam vazias. O mesmo binário
do Windows, ligado ao IP do WSL por um encaminhador TCP, não travou em nenhuma das execuções, nem os testes
rodados dentro do WSL.

**Decisão.** Atribuir o congelamento ao `wslrelay`, e não ao código. `HOSTDECK_TEST_SSH=<endereço>:<porta>` troca o
endereço usado pelos testes de `hostdeck-transfer`.

**Consequência.** `big_file_between_servers` deve rodar dentro do WSL ou com essa variável. Testes de outros crates
com muito tráfego nos dois sentidos podem sofrer o mesmo.
