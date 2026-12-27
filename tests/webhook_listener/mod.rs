//! A local webhook receiver: what arrives is handed to the test.

use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

pub struct Listener {
    pub url: String,
    payloads: mpsc::UnboundedReceiver<Value>,
}

impl Listener {
    pub async fn start() -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", socket.local_addr().unwrap());
        let (send, payloads) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = socket.accept().await {
                let send = send.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let read = stream.read(&mut chunk).await.unwrap_or(0);
                        request.extend_from_slice(&chunk[..read]);
                        let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                            if read == 0 {
                                return;
                            }
                            continue;
                        };
                        if let Ok(body) = serde_json::from_slice(&request[end + 4..]) {
                            let _ = send.send(body);
                            break;
                        }
                        if read == 0 {
                            return;
                        }
                    }
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .await;
                });
            }
        });
        Self { url, payloads }
    }

    /// Wait for the delivery of a thought with this content on `chain_key`,
    /// passing over any other delivery.
    pub async fn expect(&mut self, chain_key: &str, content: &str) {
        let found = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(payload) = self.payloads.recv().await {
                if payload["chain_key"] == chain_key && payload["thought"]["content"] == content {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(found, "no webhook for '{content}' on chain '{chain_key}'");
    }
}
