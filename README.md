# tandem-cache

**English** · [Español](docs/README.es.md) · [Português](docs/README.pt-BR.md) · [Français](docs/README.fr.md) · [Deutsch](docs/README.de.md) · [日本語](docs/README.ja.md) · [简体中文](docs/README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

Memory and [Valkey](https://valkey.io) or Redis working as one cache. The server
keeps every copy in memory up to date, and a slow server never holds a request back.

| Reading a value of 200 bytes | Median |
|---|---|
| From Valkey, on the same machine | 38.4 µs |
| From `tandem-cache`, in memory | 0.4 µs |

Measured with [evenbench](https://github.com/fernandodilland/evenbench). With a real
network in between, the difference is larger.

## Usage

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

Any type with `Serialize` and `Deserialize` can be a value. See
[`examples/two_servers.rs`](examples/two_servers.rs) for two servers that share it.

## How it works

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **Memory first.** It is so much faster that asking both at the same time would gain
  nothing.
- **The server notifies the changes** made by any other server, through
  [client-side caching](https://valkey.io/topics/client-side-caching/). If the
  connection is lost, the memory is emptied.
- **One loader at a time.** If many requests need the same value, in one server or in
  several, normally only one loads it and the others wait for it.
- **An outdated value is never stored.** If the data changes while it is being
  loaded, the loader loses the right to store what it read.
- **A slow server holds nobody back.** If it takes longer than 95% of its recent
  replies, the loader starts too, and whichever finishes first wins. By default, at
  most 5% of the reads can do this, to protect your database.
- **It works without the server.** Values are then loaded, and kept in memory for a
  second. Pending invalidations are sent when it returns.

## Before you use it

- **Changes take a moment to arrive.** After an invalidation, another server can
  return the old value until the notice reaches it, usually in less than a
  millisecond. Do not use it for what must be exact, such as a balance.
- **Invalidate after every change.** The cache does not know what happens in your
  database. The expiry is only a safety net.
- **Keep the prefix for this cache only.** The server notifies everything that
  changes under it.
- **Clusters are not supported.** It needs Valkey, or Redis 7.0 or later, with a
  single primary.

## How it is tested

The test suite runs against real Valkey and Redis servers. It slows the network down,
cuts it, cancels requests half way, and has several caches changing and reading the
same keys at the same time, to check that none is left with an old value.

## Features

| Feature | Adds |
|---|---|
| `tls` | `rediss://` addresses |

## Minimum supported Rust version

Rust 1.88.

## Contributing

Bug reports, ideas and pull requests are welcome. Read
[CONTRIBUTING.md](CONTRIBUTING.md) first, and use
[Discussions](https://github.com/fernandodilland/tandem-cache/discussions) for questions.

## License

[tandem-cache](https://github.com/fernandodilland/tandem-cache) is released under the [MIT license](LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

This project is not affiliated with Valkey or Redis.
