# 0014: clientes próprios para Google Drive, Dropbox e OneDrive

**Contexto.** O OpenDAL tem esses serviços, mas não expõe a troca do refresh token (a Microsoft o renova) nem
permite apontar para um servidor de teste.

**Decisão.** S3 e WebDAV usam OpenDAL. Os três serviços OAuth usam `reqwest` direto, só com as chamadas de criar,
ler, listar e apagar.

**Consequência.** Tokens renovados são persistidos e o fluxo inteiro é testável localmente. Em troca, mudanças
nessas APIs são manutenção nossa.
