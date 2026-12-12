use futures_util::{SinkExt, StreamExt};
use local_share::server::{serve, ServerStatus};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "test-token-0123456789";

async fn start_server() -> (u16, tokio::sync::watch::Sender<bool>) {
    let (port, tx, _status) = start_server_with_status().await;
    (port, tx)
}

async fn start_server_with_status() -> (
    u16,
    tokio::sync::watch::Sender<bool>,
    Arc<Mutex<ServerStatus>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let status = Arc::new(Mutex::new(ServerStatus::default()));
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(serve(listener, TOKEN.into(), status.clone(), rx, 0));
    tokio::time::sleep(Duration::from_millis(100)).await;
    (port, tx, status)
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

async fn connect(port: u16) -> Ws {
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/"))
        .await
        .unwrap();
    ws
}

// Read until a JSON text message with given type; return it. Skips Ping frames.
async fn read_until(ws: &mut Ws, ty: &str) -> Value {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timeout")
            .expect("stream ended")
            .unwrap();
        if let Message::Text(t) = m {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["type"] == ty {
                return v;
            }
        }
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

#[tokio::test]
async fn http_healthz() {
    let (port, _tx) = start_server().await;
    let mut s = TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).await.unwrap();
    assert!(buf.contains("\"authRequired\":true"), "resp: {buf}");
}

#[tokio::test]
async fn qr_url_contains_token_and_token_authenticates() {
    let (port, _tx) = start_server().await;
    // GET /qr like the web client does (X-Access-Token header)
    let mut s = TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let req = format!(
        "GET /qr HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Access-Token: {TOKEN}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).await.unwrap();
    let body = buf.split("\r\n\r\n").nth(1).expect("http body");
    let v: Value = serde_json::from_str(body).expect("qr json");
    let url = v["url"].as_str().unwrap();
    assert!(
        url.contains(&format!("?token={TOKEN}")),
        "qr url lacks token: {url}"
    );
    assert!(
        v["qr"]
            .as_str()
            .unwrap()
            .starts_with("data:image/svg+xml;base64,"),
        "qr payload not svg data url"
    );
    // Phone simulation: take token straight from the QR url, auth WS with it.
    let token_from_qr = url.split("?token=").nth(1).unwrap();
    let mut c = connect(port).await;
    send(&mut c, json!({"type":"auth","token":token_from_qr})).await;
    read_until(&mut c, "auth-ok").await;
}

#[tokio::test]
async fn safari_style_raw_handshake_accepted() {
    let (port, _tx) = start_server().await;
    // Mimic iPhone Safari: GET / (no subprotocol), keep-alive+Upgrade, Origin with port.
    let mut s = TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let req = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: keep-alive, Upgrade\r\nUpgrade: websocket\r\nOrigin: http://127.0.0.1:{port}\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = [0u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .expect("read timeout")
        .unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(
        resp.starts_with("HTTP/1.1 101"),
        "expected 101 upgrade, got: {resp}"
    );
}

#[tokio::test]
async fn join_code_authenticates_ws_and_qr() {
    let (port, _tx, status) = start_server_with_status().await;
    let code = status.lock().unwrap().join_code.clone();
    assert_eq!(code.len(), 4, "join code must be 4 digits: {code:?}");
    assert!(
        code.chars().all(|c| c.is_ascii_digit()),
        "join code digits only: {code:?}"
    );

    // wrong code rejected
    let mut bad = connect(port).await;
    let wrong = format!("{:04}", (code.parse::<u32>().unwrap() + 1) % 10000);
    send(&mut bad, json!({"type":"auth","token":wrong})).await;
    let e = read_until(&mut bad, "auth-error").await;
    assert_eq!(e["code"], "AUTH_FAILED");

    // correct code authenticates WS (device opened IP manually, no QR token)
    let mut c = connect(port).await;
    send(&mut c, json!({"type":"auth","token":code})).await;
    read_until(&mut c, "auth-ok").await;

    // /qr also accepts the code and still returns the full-token URL
    let mut s = TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let req = format!(
        "GET /qr HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Access-Token: {code}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).await.unwrap();
    assert!(buf.contains("200"), "qr with code: {buf}");
    assert!(
        buf.contains(&format!("?token={TOKEN}")),
        "qr url must contain full token: {buf}"
    );
}

#[tokio::test]
async fn chat_and_file_relay() {
    let (port, _tx) = start_server().await;
    let mut c1 = connect(port).await;
    send(&mut c1, json!({"type":"auth","token":TOKEN})).await;
    let ok = read_until(&mut c1, "auth-ok").await;
    assert_eq!(ok["limits"]["maxFileSize"], json!(100 * 1024 * 1024));
    send(
        &mut c1,
        json!({"type":"hello","name":"Ann","clientId":"tab1"}),
    )
    .await;
    let w1 = read_until(&mut c1, "welcome").await;
    let id1 = w1["id"].as_str().unwrap().to_string();
    assert_eq!(w1["name"], "Ann");

    let mut c2 = connect(port).await;
    send(&mut c2, json!({"type":"auth","token":TOKEN})).await;
    read_until(&mut c2, "auth-ok").await;
    send(&mut c2, json!({"type":"guest","clientId":"tab2"})).await;
    let w2 = read_until(&mut c2, "welcome").await;
    let id2 = w2["id"].as_str().unwrap().to_string();
    assert_eq!(w2["name"], "user-1");

    // broadcast chat c1 -> c2
    send(&mut c1, json!({"type":"chat","text":"hello all"})).await;
    let m = read_until(&mut c2, "chat").await;
    assert_eq!(m["text"], "hello all");
    assert_eq!(m["from"], "Ann");

    // targeted file c1 -> c2 only
    send(&mut c1, json!({"type":"file-start","fileId":"file1","name":"a.txt","mime":"text/plain","size":3,"target":id2.clone()})).await;
    let ack = read_until(&mut c1, "file-start-ack").await;
    assert_eq!(ack["recipients"], 1);
    let fs = read_until(&mut c2, "file-start").await;
    assert_eq!(fs["name"], "a.txt");

    let mut chunk = vec![5u8];
    chunk.extend_from_slice(b"file1abc");
    c1.send(Message::Binary(chunk.clone().into()))
        .await
        .unwrap();
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), c2.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Binary(b) = m {
            assert_eq!(b.as_ref(), chunk.as_slice());
            break;
        }
    }
    send(&mut c1, json!({"type":"file-end","fileId":"file1"})).await;
    read_until(&mut c2, "file-end").await;
    read_until(&mut c1, "file-end-ack").await;
    let _ = id1;
}

async fn named_client(port: u16, name: &str, tab: &str) -> (Ws, String) {
    let mut c = connect(port).await;
    send(&mut c, json!({"type":"auth","token":TOKEN})).await;
    read_until(&mut c, "auth-ok").await;
    send(&mut c, json!({"type":"hello","name":name,"clientId":tab})).await;
    let w = read_until(&mut c, "welcome").await;
    (c, w["id"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn targeted_chat_isolation_and_offline_target() {
    let (port, _tx) = start_server().await;
    let (mut c1, _id1) = named_client(port, "Ann", "t1").await;
    let (mut c2, id2) = named_client(port, "Bob", "t2").await;
    let (mut c3, _id3) = named_client(port, "Cat", "t3").await;
    send(
        &mut c1,
        json!({"type":"chat","text":"only bob","target":id2}),
    )
    .await;
    let m = read_until(&mut c2, "chat").await;
    assert_eq!(m["text"], "only bob");
    // c3 must NOT receive the targeted chat
    let got = tokio::time::timeout(Duration::from_millis(400), read_until(&mut c3, "chat")).await;
    assert!(got.is_err(), "c3 got targeted chat: {got:?}");
    // offline target -> structured error to sender
    send(
        &mut c1,
        json!({"type":"chat","text":"anyone?","target":"missingid"}),
    )
    .await;
    let e = read_until(&mut c1, "error").await;
    assert_eq!(e["code"], "TARGET_NOT_FOUND");
}

#[tokio::test]
async fn non_owner_cannot_chunk_or_finish() {
    let (port, _tx) = start_server().await;
    let (mut c1, _id1) = named_client(port, "Ann", "t1").await;
    let (mut c2, id2) = named_client(port, "Bob", "t2").await;
    let (mut c3, _id3) = named_client(port, "Cat", "t3").await;
    send(&mut c1, json!({"type":"file-start","fileId":"file9","name":"a.txt","mime":"text/plain","size":3,"target":id2})).await;
    read_until(&mut c1, "file-start-ack").await;
    read_until(&mut c2, "file-start").await;
    // c3 injects a chunk for c1's transfer -> forbidden, not relayed
    let mut chunk = vec![5u8];
    chunk.extend_from_slice(b"file9xyz");
    c3.send(Message::Binary(chunk.into())).await.unwrap();
    let e = read_until(&mut c3, "error").await;
    assert_eq!(e["code"], "TRANSFER_FORBIDDEN");
    assert_eq!(e["fileId"], "file9");
    // c3 tries to finish c1's transfer -> forbidden, no file-end-ack for c3
    send(&mut c3, json!({"type":"file-end","fileId":"file9"})).await;
    let e = read_until(&mut c3, "error").await;
    assert_eq!(e["code"], "TRANSFER_FORBIDDEN");
    // owner completes normally
    let mut c = vec![5u8];
    c.extend_from_slice(b"file9abc");
    c1.send(Message::Binary(c.into())).await.unwrap();
    send(&mut c1, json!({"type":"file-end","fileId":"file9"})).await;
    read_until(&mut c1, "file-end-ack").await;
}

#[tokio::test]
async fn disallowed_origin_closed_4403() {
    let (port, _tx) = start_server().await;
    let mut req = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("origin", "http://evil.example".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("upgrade should succeed then close");
    let m = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match m {
        Message::Close(Some(f)) => assert_eq!(
            f.code,
            tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Library(4403)
        ),
        other => panic!("expected close 4403, got {other:?}"),
    }
}

#[tokio::test]
async fn wrong_token_closed_4401() {
    let (port, _tx) = start_server().await;
    let mut c = connect(port).await;
    send(
        &mut c,
        json!({"type":"auth","token":"wrong-token-xxxxxxxx"}),
    )
    .await;
    let err = read_until(&mut c, "auth-error").await;
    assert_eq!(err["code"], "AUTH_FAILED");
    let m = tokio::time::timeout(Duration::from_secs(5), c.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match m {
        Message::Close(Some(f)) => assert_eq!(
            f.code,
            tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Library(4401)
        ),
        other => panic!("expected close 4401, got {other:?}"),
    }
}
