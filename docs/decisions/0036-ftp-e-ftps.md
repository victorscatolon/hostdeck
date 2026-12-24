# 0036: FTP e FTPS

**Contexto.** Hospedagens compartilhadas muitas vezes só oferecem FTP, e várias sessões do WinSCP usam esse protocolo.

**Decisão.** Um host tem protocolo: SSH, FTP, FTPS (`AUTH TLS`) ou FTPS implícito. Os três últimos só têm arquivos; para o
resto do app são mais um tipo de `Endpoint`, com a mesma fila, edição e comparação de pastas. O cliente é próprio
(`crates/transfer/src/ftp`), sobre `rustls`: precisávamos controlar o reuso da sessão TLS e o que fazer quando o servidor
não explica um erro.

- **Segurança.** FTPS nunca recua para FTP. O certificado é conferido antes de enviar a senha: se não for de uma autoridade
  reconhecida, o usuário aprova a impressão digital, guardada como a chave de um servidor SSH, e uma troca bloqueia a
  conexão. O endereço que o servidor manda em `PASV` é ignorado. FTP sem cifra é permitido, com aviso no cadastro.
- **TLS 1.2 antes do 1.3.** Muitos servidores exigem que o canal de dados retome a sessão da própria conexão de controle.
  No 1.3 cada retomada gasta um tíquete, e envios não recebem novos. O 1.3 fica para quem não aceita o 1.2.
- **Conexões.** Até oito por host, reduzidas ao que o servidor aceitar. Paradas, são testadas antes do uso.
- **Links.** O ProFTPD descreve em `MLST` um link para pasta como pasta. Antes de excluir, na dúvida, o tipo vem da
  listagem da pasta de cima, para nunca apagar o conteúdo apontado.
- **Envio.** Vai para um arquivo temporário e troca de nome no fim, depois de conferir o tamanho com `SIZE`. O canal de
  dados só é fechado depois do servidor: fechar antes perdia o final do arquivo.

**Consequências.** Um arquivo é lido e gravado em sequência, então a velocidade em enlaces lentos depende de uma conexão só.
O dono não é preservado. Durante o envio, o temporário tem as permissões padrão do servidor, mesmo que o arquivo final seja
restrito. Sem `MLSD`, as datas das listagens vêm sem segundos; a comparação de pastas busca a exata, um pedido por arquivo.
Links quebrados não aparecem na lista de servidores que os omitem, mas são excluídos com a pasta. Não há modo ativo nem
proxy. Testado contra vsftpd e ProFTPD; IIS, FileZilla Server e Pure-FTPd ainda não.
