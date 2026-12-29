# tandem-cache

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) · **Deutsch** · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

Arbeitsspeicher und [Valkey](https://valkey.io) oder Redis arbeiten als ein
Cache zusammen. Der Server hält jede Kopie im Speicher aktuell, und ein langsamer
Server hält nie einen Request auf.

| Lesen eines Werts von 200 Bytes | Median |
|---|---|
| Aus Valkey, auf derselben Maschine | 38.4 µs |
| Aus `tandem-cache`, im Speicher | 0.4 µs |

Gemessen mit [evenbench](https://github.com/fernandodilland/evenbench). Mit einem
echten Netzwerk dazwischen ist der Unterschied größer.

## Verwendung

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

Jeder Typ mit `Serialize` und `Deserialize` kann ein Wert sein. Zwei Server, die
ihn gemeinsam nutzen, zeigt
[`examples/two_servers.rs`](../examples/two_servers.rs).

## Wie es funktioniert

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **Zuerst der Speicher.** Er ist so viel schneller, dass es nichts brächte,
  beide gleichzeitig zu fragen.
- **Der Server meldet die Änderungen**, die ein anderer Server vornimmt, über
  [Client-Side Caching](https://valkey.io/topics/client-side-caching/). Geht die
  Verbindung verloren, wird der Speicher geleert.
- **Nur ein Loader zur Zeit.** Wenn viele Requests denselben Wert brauchen, in
  einem Server oder in mehreren, lädt ihn normalerweise nur einer, und die
  anderen warten auf ihn.
- **Ein veralteter Wert wird nie gespeichert.** Ändern sich die Daten, während
  sie geladen werden, verliert der Loader das Recht, das Gelesene zu speichern.
- **Ein langsamer Server hält niemanden auf.** Braucht er länger als bei 95%
  seiner letzten Antworten, startet auch der Loader, und wer zuerst fertig ist,
  gewinnt. Standardmäßig dürfen das höchstens 5% der Lesezugriffe tun, um deine
  Datenbank zu schützen.
- **Es funktioniert ohne den Server.** Die Werte werden dann geladen und eine
  Sekunde lang im Speicher gehalten. Ausstehende Invalidierungen werden
  gesendet, wenn er zurückkehrt.

## Bevor du es verwendest

- **Änderungen brauchen einen Moment, bis sie ankommen.** Nach einer
  Invalidierung kann ein anderer Server noch den alten Wert zurückgeben, bis ihn
  die Benachrichtigung erreicht, meist in weniger als einer Millisekunde.
  Verwende es nicht für das, was exakt sein muss, etwa einen Kontostand.
- **Invalidiere nach jeder Änderung.** Der Cache weiß nicht, was in deiner
  Datenbank passiert. Der Ablauf ist nur ein Sicherheitsnetz.
- **Reserviere das Präfix allein für diesen Cache.** Der Server meldet alles, was
  sich darunter ändert.
- **Cluster werden nicht unterstützt.** Es braucht Valkey oder Redis 7.0 oder
  neuer, mit einem einzigen Primary.

## Wie es getestet wird

Die Testsuite läuft gegen echte Valkey- und Redis-Server. Sie bremst das
Netzwerk, trennt es, bricht Requests auf halbem Weg ab und lässt mehrere Caches
gleichzeitig dieselben Schlüssel ändern und lesen, um zu prüfen, dass keiner mit
einem alten Wert zurückbleibt.

## Features

| Feature | Ergänzt |
|---|---|
| `tls` | `rediss://`-Adressen |

## Minimal unterstützte Rust-Version

Rust 1.88.

## Mitwirken

Fehlerberichte, Ideen und Pull Requests sind willkommen. Lies zuerst
[CONTRIBUTING.md](../CONTRIBUTING.md) und nutze die
[Discussions](https://github.com/fernandodilland/tandem-cache/discussions) für
Fragen.

## Lizenz

[tandem-cache](https://github.com/fernandodilland/tandem-cache) wird unter der
[MIT-Lizenz](../LICENSE) veröffentlicht.
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

Dieses Projekt steht in keiner Verbindung zu Valkey oder Redis.
