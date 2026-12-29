// SPDX-License-Identifier: AGPL-3.0-only
//! `/mcp` checks identity before reading the body.
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[tokio::test]
async fn an_unknown_caller_is_refused_without_waiting_for_its_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    let router = arcula_server::router_at(store, false, path);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap();
    });
    for authorization in ["", "Authorization: Bearer inconnu\r\n"] {
        let mut stream = TcpStream::connect(address).await.unwrap();
        // A body announced but never sent: only a response without reading can come out.
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
             {authorization}Content-Length: 1000000\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut status = [0_u8; 12];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut status))
            .await
            .expect("the server waits for the body before checking identity")
            .unwrap();
        assert_eq!(&status, b"HTTP/1.1 401");
    }
}
