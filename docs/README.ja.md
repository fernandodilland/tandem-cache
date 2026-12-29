# tandem-cache

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · **日本語** · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

メモリと、[Valkey](https://valkey.io) または Redis が、1 つのキャッシュとして連携します。サーバーがメモリ上のすべてのコピーを最新に保ち、サーバーが遅くてもリクエストが待たされることはありません。

| 200 バイトの値の読み取り | 中央値 |
|---|---|
| 同じマシン上の Valkey から | 38.4 µs |
| `tandem-cache` のメモリから | 0.4 µs |

[evenbench](https://github.com/fernandodilland/evenbench) で計測しました。実際のネットワークを挟むと、差はさらに大きくなります。

## 使い方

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

`Serialize` と `Deserialize` を実装する型であれば、どれでも値にできます。2 つのサーバーでキャッシュを共有する例は、[`examples/two_servers.rs`](../examples/two_servers.rs) を参照してください。

## 仕組み

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **まずメモリを参照します。** メモリのほうがはるかに速いため、両方に同時に問い合わせても得るものはありません。
- **サーバーが変更を通知します。** 他のサーバーによる変更は、[クライアントサイドキャッシュ](https://valkey.io/topics/client-side-caching/)の仕組みで通知されます。接続が切れた場合は、メモリを空にします。
- **ローダーは一度に 1 つです。** 1 つまたは複数のサーバーで多数のリクエストが同じ値を必要とする場合、通常は 1 つだけが読み込み、他はその完了を待ちます。
- **古くなった値は保存しません。** 読み込み中にデータが変更された場合、ローダーは読み取った値を保存する権利を失います。
- **遅いサーバーに足止めされることはありません。** 直近の応答の 95% にかかった時間を超えた場合はローダーも起動し、先に完了したほうを採用します。データベースを保護するため、デフォルトでは、これを行えるのは読み取りの最大 5% です。
- **サーバーがなくても動作します。** その場合、値はローダーで読み込み、1 秒間メモリに保持します。保留中の無効化は、サーバーが復帰したときに送信します。

## 使う前に

- **変更が反映されるまでには少し時間がかかります。** 無効化の後、通知が届くまでの間、他のサーバーは古い値を返す可能性があります。この時間は通常 1 ミリ秒未満です。残高のように正確でなければならないものには使わないでください。
- **変更のたびに無効化してください。** キャッシュは、データベースで何が起きたかを把握できません。有効期限は、あくまで安全策です。
- **プレフィックスは、このキャッシュ専用にしてください。** サーバーは、そのプレフィックス配下の変更をすべて通知します。
- **クラスターには対応していません。** 単一のプライマリを持つ Valkey、または Redis 7.0 以降が必要です。

## テスト方法

テストスイートは、実際の Valkey と Redis のサーバーに対して実行します。ネットワークを遅くしたり、切断したり、リクエストを途中でキャンセルしたり、複数のキャッシュで同じキーの変更と読み取りを同時に行ったりして、古い値が残るキャッシュがないことを確認します。

## フィーチャー

| フィーチャー | 追加されるもの |
|---|---|
| `tls` | `rediss://` アドレス |

## サポートする最小の Rust バージョン

Rust 1.88 です。

## コントリビューション

バグ報告、アイデア、プルリクエストを歓迎します。まず [CONTRIBUTING.md](../CONTRIBUTING.md) をお読みください。質問には [Discussions](https://github.com/fernandodilland/tandem-cache/discussions) をご利用ください。

## ライセンス

[tandem-cache](https://github.com/fernandodilland/tandem-cache) は [MIT ライセンス](../LICENSE)の下で公開されています。Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

このプロジェクトは Valkey および Redis とは提携していません。
