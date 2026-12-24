# 0020: SSH com `russh` 0.67 e `ring`

**Contexto.** O núcleo precisa de um cliente SSH em Rust, assíncrono e sem OpenSSL.

**Decisão.** `russh` sem as features padrão, com `ring`. Ficam de fora a compressão, CBC, 3DES, DSA e o SHA-1,
tanto em MAC quanto em assinatura: RSA só com SHA-2, na chave do host e na do usuário. O ECDH NIST entra no fim da
lista, para servidores em modo FIPS. A ordem de cifras é a do russh: AES-GCM primeiro não deu ganho medido.

**Consequências.**
- Servidores que só falam SHA-1 (OpenSSH anterior a 7.2) são recusados com erro claro.
- O crate `rsa` tem o aviso RUSTSEC-2023-0071 (tempo de execução variável), a ser tratado no `cargo audit`.
- O russh não lê enquanto escreve. Contra um servidor igual, os dois lados travam com volume nos dois sentidos. O
  transporte lê até 16 MB adiante quando a escrita bloqueia (`stream.rs`).
- Em nível `debug`, o russh registra dados de assinatura do agent. O log do app deve limitar `russh` a `warn`.
