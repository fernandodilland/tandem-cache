# tandem-cache

[English](../README.md) · [Español](README.es.md) · **Português** · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

Memória e [Valkey](https://valkey.io) ou Redis funcionando como um único cache.
O servidor mantém todas as cópias em memória atualizadas, e um servidor lento
nunca segura uma requisição.

| Leitura de um valor de 200 bytes | Mediana |
|---|---|
| Do Valkey, na mesma máquina | 38.4 µs |
| Do `tandem-cache`, em memória | 0.4 µs |

Medido com o [evenbench](https://github.com/fernandodilland/evenbench). Com uma
rede real no meio, a diferença é maior.

## Uso

```sh
cargo add tandem-cache redis
```

```rust,no_run
use std::time::Duration;
use tandem_cache::TandemCache;

async fn price(id: u32) -> Result<u32, std::io::Error> {
    Ok(id * 100) // your query
}

async fn example() -> Result<(), Box<dyn std::error::Error>> {
    let client = redis::Client::open("redis://127.0.0.1/")?;
    let prices: TandemCache<u32> = TandemCache::builder(client, "shop:price:")
        .ttl(Duration::from_secs(600))
        .connect()
        .await?;

    let seven = prices.get_or_load("7", || price(7)).await?;
    println!("{seven}");

    // After changing the database, every server forgets the old value.
    prices.invalidate("7").await?;
    Ok(())
}
```

Qualquer tipo com `Serialize` e `Deserialize` pode ser um valor. Veja
[`examples/two_servers.rs`](../examples/two_servers.rs) para dois servidores que o
compartilham.

## Como funciona

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **Primeiro a memória.** Ela é tão mais rápida que consultar os dois ao mesmo
  tempo não traria nenhum ganho.
- **O servidor notifica as alterações** feitas por qualquer outro servidor, por
  meio de
  [client-side caching](https://valkey.io/topics/client-side-caching/). Se a
  conexão for perdida, a memória é esvaziada.
- **Um loader por vez.** Se muitas requisições precisam do mesmo valor, em um ou
  em vários servidores, normalmente só uma o carrega e as outras esperam por
  ela.
- **Um valor desatualizado nunca é armazenado.** Se os dados mudam enquanto
  estão sendo carregados, o loader perde o direito de armazenar o que leu.
- **Um servidor lento não segura ninguém.** Se ele demora mais do que 95% de
  suas respostas recentes, o loader também é iniciado, e vence quem terminar
  primeiro. Por padrão, no máximo 5% das leituras podem fazer isso, para
  proteger seu banco de dados.
- **Funciona sem o servidor.** Os valores são então carregados e mantidos em
  memória por um segundo. As invalidações pendentes são enviadas quando ele
  volta.

## Antes de usar

- **As alterações levam um instante para chegar.** Depois de uma invalidação,
  outro servidor pode retornar o valor antigo até que a notificação chegue até
  ele, geralmente em menos de um milissegundo. Não o use para o que precisa ser
  exato, como um saldo.
- **Invalide após cada alteração.** O cache não sabe o que acontece no seu banco
  de dados. A expiração é apenas uma rede de segurança.
- **Reserve o prefixo somente para este cache.** O servidor notifica tudo o que
  muda sob ele.
- **Clusters não são suportados.** Ele precisa do Valkey, ou do Redis 7.0 ou
  posterior, com um único primário.

## Como é testado

A suíte de testes roda contra servidores Valkey e Redis reais. Ela deixa a rede
lenta, a derruba, cancela requisições no meio do caminho e tem vários caches
alterando e lendo as mesmas chaves ao mesmo tempo, para verificar que nenhum
fica com um valor antigo.

## Features

| Feature | O que adiciona |
|---|---|
| `tls` | endereços `rediss://` |

## Versão mínima de Rust suportada

Rust 1.88.

## Como contribuir

Relatos de bugs, ideias e pull requests são bem-vindos. Leia primeiro o
[CONTRIBUTING.md](../CONTRIBUTING.md) e use as
[Discussions](https://github.com/fernandodilland/tandem-cache/discussions) para
perguntas.

## Licença

O [tandem-cache](https://github.com/fernandodilland/tandem-cache) é distribuído
sob a [licença MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

Este projeto não é afiliado ao Valkey nem ao Redis.
