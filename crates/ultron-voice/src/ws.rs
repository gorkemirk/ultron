//! WebSocket connection to the voice providers and to the script-controlled browser.
//!
//! A thin layer over `tokio-tungstenite`: receiving may be cancelled at any point (as `select!`
//! does all the time) without losing half a message.

use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

const CONNECT_LIMIT: Duration = Duration::from_secs(12);
/// A provider that takes longer than this to accept a packet is not reachable any more.
const SEND_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug, Error)]
pub enum WsError {
    #[error("invalid address: {0}")]
    InvalidUrl(String),
    #[error("the server refused the connection (HTTP {status}): {message}")]
    Refused { status: u16, message: String },
    #[error("connection error: {0}")]
    Connection(String),
    #[error("the connection is closed")]
    Closed,
    #[error("the server did not respond in time")]
    TimedOut,
}

impl From<tungstenite::Error> for WsError {
    fn from(error: tungstenite::Error) -> Self {
        match error {
            tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => {
                WsError::Closed
            }
            tungstenite::Error::Http(response) => {
                let body = response
                    .body()
                    .as_deref()
                    .map(|body| {
                        String::from_utf8_lossy(body)
                            .trim()
                            .chars()
                            .take(300)
                            .collect()
                    })
                    .unwrap_or_default();
                WsError::Refused {
                    status: response.status().as_u16(),
                    message: body,
                }
            }
            // The address can carry the API key; these texts do not contain it.
            other => WsError::Connection(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
    Close(Option<u16>, String),
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct WsClient {
    socket: Socket,
}

pub struct WsReader {
    stream: SplitStream<Socket>,
}

pub struct WsWriter {
    sink: SplitSink<Socket, Message>,
}

impl WsClient {
    /// Connects to a `ws://` or `wss://` address with optional extra headers.
    pub async fn connect(url: &str, headers: &[(&str, &str)]) -> Result<Self, WsError> {
        let mut request = url
            .into_client_request()
            .map_err(|_| WsError::InvalidUrl("it is not a WebSocket address".to_owned()))?;
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| WsError::InvalidUrl("bad header name".to_owned()))?;
            let mut value = HeaderValue::from_str(value)
                .map_err(|_| WsError::InvalidUrl("bad header value".to_owned()))?;
            value.set_sensitive(true);
            request.headers_mut().insert(name, value);
        }
        // `true`: send small packets at once; speech is a stream of them.
        let connecting = connect_async_with_config(request, None, true);
        let (socket, _) = tokio::time::timeout(CONNECT_LIMIT, connecting)
            .await
            .map_err(|_| WsError::TimedOut)??;
        Ok(WsClient { socket })
    }

    /// Two halves for a task that reads and one that writes.
    pub fn split(self) -> (WsReader, WsWriter) {
        let (sink, stream) = self.socket.split();
        (WsReader { stream }, WsWriter { sink })
    }

    pub async fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        send(&mut self.socket, Message::text(text)).await
    }

    pub async fn close(&mut self) -> Result<(), WsError> {
        send(&mut self.socket, goodbye()).await
    }

    /// The next message. May be cancelled without losing anything.
    pub async fn recv(&mut self) -> Result<WsMessage, WsError> {
        receive(&mut self.socket).await
    }
}

impl WsWriter {
    pub async fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        send(&mut self.sink, Message::text(text)).await
    }

    pub async fn close(&mut self) -> Result<(), WsError> {
        send(&mut self.sink, goodbye()).await
    }
}

impl WsReader {
    /// The next message. May be cancelled without losing anything.
    pub async fn recv(&mut self) -> Result<WsMessage, WsError> {
        receive(&mut self.stream).await
    }
}

fn goodbye() -> Message {
    Message::Close(Some(CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    }))
}

async fn send(
    sink: &mut (impl SinkExt<Message, Error = tungstenite::Error> + Unpin),
    message: Message,
) -> Result<(), WsError> {
    tokio::time::timeout(SEND_LIMIT, sink.send(message))
        .await
        .map_err(|_| WsError::TimedOut)?
        .map_err(WsError::from)
}

async fn receive(
    stream: &mut (impl StreamExt<Item = Result<Message, tungstenite::Error>> + Unpin),
) -> Result<WsMessage, WsError> {
    loop {
        return Ok(match stream.next().await.ok_or(WsError::Closed)?? {
            Message::Text(text) => WsMessage::Text(text.as_str().to_owned()),
            Message::Binary(bytes) => WsMessage::Binary(bytes.to_vec()),
            Message::Close(frame) => match frame {
                Some(frame) => {
                    WsMessage::Close(Some(frame.code.into()), frame.reason.as_str().to_owned())
                }
                None => WsMessage::Close(None, String::new()),
            },
            // Pings are answered by the library while reading.
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// A server that says what the closure tells it to, on a free local port.
    async fn serve<F, Fut>(talk: F) -> String
    where
        F: FnOnce(WebSocketStream<TcpStream>) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            talk(tokio_tungstenite::accept_async(stream).await.unwrap()).await;
        });
        format!("ws://{address}/live")
    }

    #[tokio::test]
    async fn messages_go_both_ways_and_pings_stay_hidden() {
        let url = serve(|mut socket| async move {
            let hello = socket.next().await.unwrap().unwrap();
            socket.send(Message::Ping(vec![1].into())).await.unwrap();
            socket.send(hello).await.unwrap();
            socket.close(None).await.unwrap();
        })
        .await;
        let mut client = WsClient::connect(&url, &[("x-test", "1")]).await.unwrap();
        client.send_text("Merhaba şğı").await.unwrap();
        assert_eq!(
            client.recv().await.unwrap(),
            WsMessage::Text("Merhaba şğı".to_owned())
        );
        assert!(matches!(
            client.recv().await.unwrap(),
            WsMessage::Close(_, _)
        ));
    }

    #[tokio::test]
    async fn a_cancelled_receive_loses_nothing() {
        let big = "ses".repeat(200_000);
        let expected = big.clone();
        let url = serve(|mut socket| async move {
            for _ in 0..3 {
                socket.send(Message::text(big.clone())).await.unwrap();
            }
            let _ = socket.next().await;
        })
        .await;
        let mut client = WsClient::connect(&url, &[]).await.unwrap();
        let mut received = 0;
        while received < 3 {
            tokio::select! {
                biased;
                message = client.recv() => {
                    assert_eq!(message.unwrap(), WsMessage::Text(expected.clone()));
                    received += 1;
                }
                () = tokio::time::sleep(Duration::from_micros(50)) => {}
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_tells_the_status() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 2048]).await;
            let answer = "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 5\r\n\r\nquota";
            stream.write_all(answer.as_bytes()).await.unwrap();
        });
        match WsClient::connect(&format!("ws://{address}/"), &[]).await {
            Err(WsError::Refused { status: 429, .. }) => {}
            other => panic!("{:?}", other.err()),
        }
    }
}
