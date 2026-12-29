//! Two servers of the same application, sharing a cache.
//!
//! ```sh
//! cargo run --example two_servers -- redis://127.0.0.1/
//! ```
use std::{convert::Infallible, env, time::Duration};
use tandem_cache::TandemCache;
use tokio::time::{Instant, sleep};

async fn slow_query(price: u32) -> Result<u32, Infallible> {
    sleep(Duration::from_millis(80)).await;
    Ok(price)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = env::args().nth(1);
    let client = redis::Client::open(url.as_deref().unwrap_or("redis://127.0.0.1/"))?;
    let connect = || TandemCache::<u32>::builder(client.clone(), "example:price:").connect();
    let (first, second) = (connect().await?, connect().await?);
    first.invalidate("7").await?;

    for (name, server) in [
        ("first, from the database", &first),
        ("second, from Valkey", &second),
        ("second, from memory", &second),
    ] {
        let start = Instant::now();
        let price = server.get_or_load("7", || slow_query(100)).await?;
        println!("{price} in {:>10.2?}  {name}", start.elapsed());
        sleep(Duration::from_millis(20)).await;
    }

    first.insert("7", &120).await?;
    let start = Instant::now();
    while second.get("7").await.as_deref() != Some(&120) {
        tokio::task::yield_now().await;
    }
    println!(
        "the second server saw the new price {:.2?} later",
        start.elapsed()
    );
    println!("{:?}", second.stats());
    Ok(())
}
