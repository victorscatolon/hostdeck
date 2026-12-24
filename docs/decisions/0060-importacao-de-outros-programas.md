# 0060: Importação do WinSCP e do DBeaver

**Contexto.** Os dois guardam senhas com cifras de chave conhecida: o WinSCP as embaralha no `WinSCP.ini`, e o DBeaver usa
AES-128 com uma chave fixa publicada no código dele. Só uma senha mestra no programa de origem as protege de fato.

**Decisão.** `hostdeck-import` lê os arquivos e grava no cofre. A prévia informa só se há senha, nunca o valor. Senha sob
senha mestra não é importada; no host, ela é pedida ao conectar. Saltos e túneis reaproveitam hosts com o mesmo endereço,
porta e usuário. Pastas do WinSCP viram grupos; as do DBeaver viram tags, porque bancos não têm grupo. O tipo "dev" do
DBeaver é ignorado, por ser o padrão de toda conexão nova.

**Consequências.** Sessões FTP e FTPS viram hosts só de arquivos (ADR 0036), sem o túnel. WebDAV, S3 e outros
bancos aparecem na lista, mas não podem ser escolhidos. Chaves de
servidor não são importadas: a primeira conexão pede a conferência. O registro do Windows, onde o WinSCP instalado guarda as
sessões, não é lido; é preciso exportar o `.ini`.
