//! A network between the cache and the server that can be made slow or cut.
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, tcp::OwnedReadHalf, tcp::OwnedWriteHalf},
    sync::watch,
    time::sleep,
};

pub struct Proxy {
    port: u16,
    delay: Arc<AtomicU64>,
    /// Whether connections are accepted. Setting it to false closes them.
    open: watch::Sender<bool>,
}

impl Proxy {
    pub async fn start(target: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let delay = Arc::new(AtomicU64::new(0));
        let (open, state) = watch::channel(true);
        let wait = Arc::clone(&delay);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                if !*state.borrow() {
                    continue;
                }
                let server = TcpStream::connect(&target).await.unwrap();
                client.set_nodelay(true).unwrap();
                server.set_nodelay(true).unwrap();
                let (from_client, to_client) = client.into_split();
                let (from_server, to_server) = server.into_split();
                let none = Arc::new(AtomicU64::new(0));
                tokio::spawn(copy(from_client, to_server, none, state.clone()));
                tokio::spawn(copy(
                    from_server,
                    to_client,
                    Arc::clone(&wait),
                    state.clone(),
                ));
            }
        });
        Self { port, delay, open }
    }

    pub fn url(&self) -> String {
        format!("redis://127.0.0.1:{}/", self.port)
    }

    pub fn delay(&self, delay: Duration) {
        self.delay
            .store(u64::try_from(delay.as_millis()).unwrap(), SeqCst);
    }

    pub fn cut(&self) {
        self.open.send(false).unwrap();
    }

    pub fn repair(&self) {
        self.open.send(true).unwrap();
    }
}

async fn copy(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    delay: Arc<AtomicU64>,
    mut open: watch::Receiver<bool>,
) {
    let mut buffer = vec![0; 65_536];
    loop {
        let read = tokio::select! {
            read = from.read(&mut buffer) => read.unwrap_or(0),
            _ = open.wait_for(|open| !open) => 0,
        };
        if read == 0 {
            return;
        }
        sleep(Duration::from_millis(delay.load(SeqCst))).await;
        if to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
}
