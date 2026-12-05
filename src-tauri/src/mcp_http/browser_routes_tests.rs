use super::*;
use crate::browser::screencast::{FRAME_HEADER_LEN, Frame};
use axum::Router;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as ClientFrame;

/// Serves `pump` over a real socket with a hand-fed frame channel.
async fn serve(frames: mpsc::UnboundedReceiver<Frame>) -> String {
    let frames = Arc::new(tokio::sync::Mutex::new(Some(frames)));
    let app = Router::new().route(
        "/browser/{id}/stream",
        get(move |ws: WebSocketUpgrade, Path(_id): Path<String>| {
            let frames = frames.clone();
            async move {
                let rx = frames.lock().await.take().unwrap();
                ws.on_upgrade(move |socket| async move {
                    let mut rx = rx;
                    pump(socket, &mut rx, Box::new(|_| Box::pin(async {}))).await
                })
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("ws://{addr}/browser/9/stream")
}

// Catches: a frame sent as base64/JSON text, or split in two messages, which the WebView
// would have to reassemble and decode on the main thread.
#[tokio::test]
async fn a_frame_arrives_as_one_binary_message_with_the_header_in_front() {
    let (sink, frames) = mpsc::unbounded_channel();
    let url = serve(frames).await;
    let (mut client, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let frame = Frame {
        seq: 5,
        width: 1600,
        height: 1200,
        jpeg: vec![0xFF, 0xD8, 1, 2, 3],
    };
    sink.send(frame.clone()).unwrap();
    let message = tokio::time::timeout(std::time::Duration::from_secs(5), client.next())
        .await
        .expect("a message")
        .unwrap()
        .unwrap();
    let ClientFrame::Binary(bytes) = message else {
        panic!("expected binary, got {message:?}")
    };
    assert_eq!(bytes.len(), FRAME_HEADER_LEN + frame.jpeg.len());
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 5);
    assert_eq!(&bytes[FRAME_HEADER_LEN..], &frame.jpeg[..]);
    // A client message must not end the stream.
    client
        .send(ClientFrame::Text(r#"{"type":"drawn","seq":5}"#.into()))
        .await
        .unwrap();
    sink.send(Frame { seq: 6, ..frame }).unwrap();
    assert!(matches!(
        client.next().await.unwrap().unwrap(),
        ClientFrame::Binary(_)
    ));
}

// Catches malformed tab IDs changing the HTTP status or JSON error body.
#[tokio::test]
async fn malformed_tab_id_keeps_the_json_error_response() {
    let response = unsubscribe(Path("not-a-tab".to_owned())).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"error": "invalid browser tab id \"not-a-tab\""})
    );
}

// Catches: the WS accepting a shape the IPC commands do not (input/drawn/resize drift).
#[test]
fn client_messages_use_the_ipc_argument_names() {
    let parse = |text: &str| serde_json::from_str::<ClientMessage>(text).unwrap();
    assert!(matches!(
        parse(r#"{"type":"drawn","seq":3}"#),
        ClientMessage::Drawn { seq: 3 }
    ));
    assert!(matches!(
        parse(r#"{"type":"resize","width":800,"height":600,"dpr":2}"#),
        ClientMessage::Resize {
            width: 800,
            height: 600,
            ..
        }
    ));
    assert!(matches!(
        parse(r#"{"type":"input","input":{"k":1}}"#),
        ClientMessage::Input { .. }
    ));
    assert!(serde_json::from_str::<ClientMessage>(r#"{"type":"nope"}"#).is_err());
}
