# 0035. Edição em programa externo

**Decisão.**
- Cada sessão usa uma pasta privada, com uma subpasta por arquivo para manter o nome original. Observa a
  subpasta, e não o arquivo, porque editores salvam por rename.
- Após 400 ms de silêncio, compara o hash com o último enviado. Eventos sem mudança real não geram envio.
- O envio exige que o servidor ainda tenha a versão baixada. Se não, avisa `remoteChanged` e espera
  `upload(file, true)`.
- Um arquivo de trava distingue sessões vivas de sobras de quedas. Uma edição salva e não enviada nunca é
  apagada, nem ao encerrar nem na limpeza da próxima abertura.
