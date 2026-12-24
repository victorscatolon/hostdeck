# 0034. O encaminhamento de localhost do WSL trava em tráfego bidirecional

**Contexto.** No Windows, a cópia remoto para remoto congelava contra o contêiner em `127.0.0.1:42022`. O mesmo
ocorreu com um teste só de `russh` e `russh-sftp`. Todas as filas do servidor estavam vazias. O mesmo binário
do Windows, ligado ao IP do WSL por um encaminhador TCP, não travou em nenhuma das execuções, nem os testes
rodados dentro do WSL.

**Decisão.** Atribuir o congelamento ao `wslrelay`, e não ao código. `HOSTDECK_TEST_SSH=<endereço>:<porta>` troca o
endereço usado pelos testes de `hostdeck-transfer`; nos de FTP, `HOSTDECK_TEST_FTP=<endereço>`, com as mesmas portas.

**Consequência.** `big_file_between_servers` deve rodar dentro do WSL ou com essa variável. Testes de outros crates
com muito tráfego nos dois sentidos podem sofrer o mesmo.

**Se a porta travar.** O `wslrelay` pode ficar preso em uma porta até com o contêiner recriado: conecta de dentro do WSL e
expira no Windows. Publique o SSH em outra porta, sem encerrar o relay, que serve a todo o WSL:
`HOSTDECK_SSH_PORT=42024 docker compose up -d --no-deps ssh`, e use `HOSTDECK_TEST_SSH_PORT=42024` nos testes de `hostdeck-db`
ou `HOSTDECK_TEST_SSH=127.0.0.1:42024` nos de `hostdeck-transfer`.
