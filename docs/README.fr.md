# tandem-cache

[English](../README.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · **Français** · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

La mémoire et [Valkey](https://valkey.io) ou Redis fonctionnant comme un seul
cache. Le serveur maintient à jour chaque copie en mémoire, et un serveur lent ne
retarde jamais une requête.

| Lecture d'une valeur de 200 octets | Médiane |
|---|---|
| Depuis Valkey, sur la même machine | 38.4 µs |
| Depuis `tandem-cache`, en mémoire | 0.4 µs |

Mesuré avec [evenbench](https://github.com/fernandodilland/evenbench). Avec un
véritable réseau entre les deux, la différence est plus grande.

## Utilisation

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

Tout type implémentant `Serialize` et `Deserialize` peut servir de valeur.
Consultez [`examples/two_servers.rs`](../examples/two_servers.rs) pour voir deux
serveurs qui le partagent.

## Comment il fonctionne

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **La mémoire d'abord.** Elle est tellement plus rapide qu'interroger les deux
  en même temps n'apporterait rien.
- **Le serveur notifie les modifications** effectuées par tout autre serveur,
  grâce à la
  [mise en cache côté client](https://valkey.io/topics/client-side-caching/). Si
  la connexion est perdue, la mémoire est vidée.
- **Un seul loader à la fois.** Si de nombreuses requêtes ont besoin de la même
  valeur, sur un ou plusieurs serveurs, normalement une seule la charge et les
  autres l'attendent.
- **Une valeur périmée n'est jamais stockée.** Si les données changent pendant
  leur chargement, le loader perd le droit de stocker ce qu'il a lu.
- **Un serveur lent ne retient personne.** S'il met plus de temps que 95% de ses
  réponses récentes, le loader démarre lui aussi, et le premier qui termine
  l'emporte. Par défaut, au plus 5% des lectures peuvent le faire, afin de
  protéger votre base de données.
- **Il fonctionne sans le serveur.** Les valeurs sont alors chargées, et
  conservées en mémoire pendant une seconde. Les invalidations en attente sont
  envoyées à son retour.

## Avant de l'utiliser

- **Les modifications mettent un instant à arriver.** Après une invalidation, un
  autre serveur peut renvoyer l'ancienne valeur jusqu'à ce que la notification
  lui parvienne, généralement en moins d'une milliseconde. Ne l'utilisez pas pour
  ce qui doit être exact, comme un solde.
- **Invalidez après chaque modification.** Le cache ne sait pas ce qui se passe
  dans votre base de données. L'expiration n'est qu'un filet de sécurité.
- **Réservez le préfixe à ce seul cache.** Le serveur notifie tout ce qui change
  sous ce préfixe.
- **Les clusters ne sont pas pris en charge.** Il nécessite Valkey, ou Redis 7.0
  ou ultérieur, avec un seul primaire.

## Comment il est testé

La suite de tests s'exécute contre de véritables serveurs Valkey et Redis. Elle
ralentit le réseau, le coupe, annule des requêtes en cours de route, et fait
modifier et lire les mêmes clés par plusieurs caches en même temps, afin de
vérifier qu'aucun ne reste avec une ancienne valeur.

## Fonctionnalités

| Fonctionnalité | Ajoute |
|---|---|
| `tls` | Les adresses `rediss://` |

## Version minimale de Rust prise en charge

Rust 1.88.

## Contribuer

Les signalements de bugs, les idées et les pull requests sont les bienvenus.
Lisez d'abord [CONTRIBUTING.md](../CONTRIBUTING.md), et utilisez les
[Discussions](https://github.com/fernandodilland/tandem-cache/discussions) pour
vos questions.

## Licence

[tandem-cache](https://github.com/fernandodilland/tandem-cache) est distribué
sous la [licence MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

Ce projet n'est pas affilié à Valkey ni à Redis.
