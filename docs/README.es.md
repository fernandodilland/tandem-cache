# tandem-cache

[English](../README.md) · **Español** · [Português](README.pt-BR.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

[![Software License](https://img.shields.io/badge/license-MIT-brightgreen.svg?style=social)](../LICENSE)
[![crates.io version](https://img.shields.io/crates/v/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![crates.io downloads](https://img.shields.io/crates/d/tandem-cache?style=social&logo=rust)](https://crates.io/crates/tandem-cache)
[![docs.rs](https://img.shields.io/docsrs/tandem-cache?style=social&logo=docsdotrs)](https://docs.rs/tandem-cache)
[![CI](https://img.shields.io/github/actions/workflow/status/fernandodilland/tandem-cache/ci.yml?style=social&logo=githubactions&label=CI)](https://github.com/fernandodilland/tandem-cache/actions/workflows/ci.yml)

La memoria y [Valkey](https://valkey.io) o Redis funcionando como un solo caché.
El servidor mantiene al día todas las copias en memoria, y un servidor lento nunca
detiene una petición.

| Lectura de un valor de 200 bytes | Mediana |
|---|---|
| Desde Valkey, en la misma máquina | 38.4 µs |
| Desde `tandem-cache`, en memoria | 0.4 µs |

Medido con [evenbench](https://github.com/fernandodilland/evenbench). Con una red
real de por medio, la diferencia es mayor.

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

Cualquier tipo con `Serialize` y `Deserialize` puede ser un valor. Consulta
[`examples/two_servers.rs`](../examples/two_servers.rs) para ver dos servidores que
lo comparten.

## Cómo funciona

```text
get_or_load ─→ memory ─→ Valkey ─→ your loader
                 ↑          │           ↑
                 └─ notices ┘           └─ also if Valkey is slow
```

- **Primero la memoria.** Es tanto más rápida que consultar ambos al mismo tiempo
  no aportaría nada.
- **El servidor notifica los cambios** hechos por cualquier otro servidor,
  mediante [client-side caching](https://valkey.io/topics/client-side-caching/). Si se
  pierde la conexión, la memoria se vacía.
- **Un loader a la vez.** Si muchas peticiones necesitan el mismo valor, en un
  servidor o en varios, normalmente solo una lo carga y las demás la esperan.
- **Nunca se guarda un valor desactualizado.** Si los datos cambian mientras se
  están cargando, el loader pierde el derecho de guardar lo que leyó.
- **Un servidor lento no detiene a nadie.** Si tarda más que el 95% de sus
  respuestas recientes, el loader también arranca, y gana el que termine primero.
  De forma predeterminada, como máximo el 5% de las lecturas puede hacer esto,
  para proteger tu base de datos.
- **Funciona sin el servidor.** En ese caso los valores se cargan y se conservan
  en memoria durante un segundo. Las invalidaciones pendientes se envían cuando el
  servidor regresa.

## Antes de usarlo

- **Los cambios tardan un momento en llegar.** Después de una invalidación, otro
  servidor puede devolver el valor anterior hasta que le llegue el aviso,
  normalmente en menos de un milisegundo. No lo uses para lo que debe ser exacto,
  como un saldo.
- **Invalida después de cada cambio.** El caché no sabe lo que pasa en tu base de
  datos. La expiración es solo una red de seguridad.
- **Reserva el prefijo solo para este caché.** El servidor notifica todo lo que
  cambia bajo él.
- **No se soportan clústeres.** Necesita Valkey, o Redis 7.0 o posterior, con un
  solo primario.

## Cómo se prueba

La suite de pruebas se ejecuta contra servidores reales de Valkey y Redis. Vuelve
lenta la red, la corta, cancela peticiones a la mitad y pone a varios cachés a
cambiar y leer las mismas llaves al mismo tiempo, para comprobar que ninguno se
quede con un valor anterior.

## Opciones

| Opción | Agrega |
|---|---|
| `tls` | Direcciones `rediss://` |

## Versión mínima de Rust

Rust 1.88.

## Cómo contribuir

Los reportes de errores, las ideas y los pull requests son bienvenidos. Primero
lee [CONTRIBUTING.md](../CONTRIBUTING.md), y usa
[Discussions](https://github.com/fernandodilland/tandem-cache/discussions) para las preguntas.

## Licencia

[tandem-cache](https://github.com/fernandodilland/tandem-cache) se publica bajo la [licencia MIT](../LICENSE).
Copyright (c) 2026 [Fernando Dilland](https://github.com/fernandodilland).

Este proyecto no tiene relación con Valkey ni con Redis.
