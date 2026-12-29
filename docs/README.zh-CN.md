# tandem-cache

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · **简体中文**

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

让内存与 [Valkey](https://valkey.io) 或 Redis 作为一个缓存协同工作。服务器使内存中的每个副本保持最新，服务器变慢也绝不会拖住请求。

| 读取一个 200 字节的值 | 中位数 |
|---|---|
| 从同一台机器上的 Valkey 读取 | 38.4 µs |
| 从 `tandem-cache` 的内存中读取 | 0.4 µs |

使用 [evenbench](https://github.com/fernandodilland/evenbench) 测量。如果中间隔着真实网络，差距会更大。

## 用法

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

任何实现了 `Serialize` 和 `Deserialize` 的类型都可以作为值。两台服务器共享缓存的示例见 [`examples/two_servers.rs`](../examples/two_servers.rs)。

## 工作原理

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **内存优先**。内存快得多，同时向两边请求不会带来任何好处。
- **服务器会通知其他任何服务器所做的变更**，通过[客户端缓存（client-side caching）](https://valkey.io/topics/client-side-caching/)实现。如果连接丢失，内存会被清空。
- **同一时间只有一个加载器**。当许多请求需要同一个值时，无论是在一台还是多台服务器上，通常只有一个请求去加载它，其他请求等待结果。
- **绝不存入过时的值**。如果数据在加载过程中发生了变化，加载器就失去了写入所读内容的权利。
- **慢的服务器不会拖住任何人**。如果它的耗时超过了近期 95% 回复的耗时，加载器也会启动，两者中先完成的胜出。默认情况下，最多 5% 的读取可以这样做，以保护你的数据库。
- **没有服务器也能工作**。此时值会被加载，并在内存中保留一秒。待处理的失效操作会在服务器恢复后发送。

## 使用之前

- **变更需要一点时间才能到达**。执行失效操作后，另一台服务器在通知到达之前仍可能返回旧值，这段时间通常不到一毫秒。不要将它用于必须精确的数据，例如余额。
- **每次变更后都要执行失效操作**。缓存并不知道你的数据库里发生了什么。过期时间只是一道保险。
- **前缀仅供本缓存使用**。该前缀下的任何变化，服务器都会发出通知。
- **不支持集群**。它需要单一主节点的 Valkey，或 Redis 7.0 及以上版本。

## 它是如何测试的

测试套件针对真实的 Valkey 和 Redis 服务器运行。它让网络变慢、切断网络、中途取消请求，并让多个缓存同时修改和读取相同的键，以检查没有任何缓存残留旧值。

## Features

| Feature | 添加的内容 |
|---|---|
| `tls` | `rediss://` 地址 |

## 最低支持的 Rust 版本

Rust 1.88。

## 参与贡献

欢迎提交 bug 报告、想法和 pull request。请先阅读 [CONTRIBUTING.md](../CONTRIBUTING.md)，有问题请到 [Discussions](https://github.com/fernandodilland/tandem-cache/discussions) 提问。

## 许可证

[tandem-cache](https://github.com/fernandodilland/tandem-cache) 基于 [MIT 许可证](../LICENSE)发布。Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland)。

本项目与 Valkey 或 Redis 没有任何关联。
