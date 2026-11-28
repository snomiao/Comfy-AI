//! The two connections the client commands make: one HTTP GET (`pair`) and
//! the WebSocket to the daemon's /ctl (everything else). Plain TCP to this
//! machine only (see url.rs).

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::{Message, WebSocket};

use crate::url::Address;

/// A response as fetch() hands it over, where it is that simple.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub enum Get {
    /// Nothing reached the server: no connection.
    Unreachable,
    /// A response this port reads as bun would.
    Answer(Response),
    /// Anything else after the request was sent: a redirect (fetch follows
    /// it), an encoded or truncated body, a connection that broke.
    Unusual,
}

/// GET `path` from the server at `address`, with the connection closed after
/// the answer.
pub fn get(address: &Address, path: &str) -> Get {
    let Ok(mut stream) = TcpStream::connect((address.host.as_str(), address.port_or_default())) else {
        return Get::Unreachable;
    };
    let host = match address.port {
        Some(port) if port != 80 => format!("{}:{port}", address.host),
        _ => address.host.clone(),
    };
    let target = if path.is_empty() { "/" } else { path };
    let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nAccept: */*\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return Get::Unusual;
    }
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if raw.len() > 1 << 20 {
                    return Get::Unusual;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Get::Unusual,
        }
    }
    parse_response(&raw).map_or(Get::Unusual, Get::Answer)
}

fn parse_response(raw: &[u8]) -> Option<Response> {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut response = httparse::Response::new(&mut headers);
    let httparse::Status::Complete(head) = response.parse(raw).ok()? else { return None };
    let status = response.code?;
    if !matches!(status, 200..=299 | 400..=599) {
        return None;
    }
    let mut length = None;
    for header in response.headers.iter() {
        let name = header.name.to_ascii_lowercase();
        let value = std::str::from_utf8(header.value).ok()?.trim();
        match name.as_str() {
            "content-length" => {
                if length.is_some() {
                    return None;
                }
                length = Some(value.parse::<usize>().ok()?);
            }
            // fetch decodes these; nothing here does.
            "transfer-encoding" | "content-encoding" => return None,
            _ => {}
        }
    }
    let body = &raw[head..];
    let body = match length {
        Some(n) if body.len() == n => body,
        Some(_) => return None,
        None => body,
    };
    Some(Response { status, body: body.to_vec() })
}

pub type Ws = WebSocket<TcpStream>;

/// Opens the WebSocket, or `None` where bun's would fire `error` (no
/// connection, a refused upgrade, a broken handshake).
pub fn connect(address: &Address, url: &str) -> Option<Ws> {
    let stream = TcpStream::connect((address.host.as_str(), address.port_or_default())).ok()?;
    let _ = stream.set_nodelay(true);
    let (ws, _) = tungstenite::client::client(url, stream).ok()?;
    Some(ws)
}

pub fn send_text(ws: &mut Ws, text: String) -> bool {
    ws.send(Message::text(text)).is_ok()
}

pub enum Frame {
    /// A text frame, or a binary one: bun's WebSocket hands that over as a
    /// Buffer, which JSON.parse reads as its UTF-8 text.
    Text(String),
    /// The time given is over.
    Timeout,
    /// The connection is closed, or broke.
    Gone,
}

/// The next data frame within `until`, answering pings on the way.
pub fn next(ws: &mut Ws, until: Instant) -> Frame {
    loop {
        let now = Instant::now();
        if now >= until {
            return Frame::Timeout;
        }
        let wait = (until - now).max(Duration::from_millis(1));
        if ws.get_mut().set_read_timeout(Some(wait)).is_err() {
            return Frame::Gone;
        }
        match ws.read() {
            Ok(Message::Text(text)) => return Frame::Text(text.as_str().to_string()),
            Ok(Message::Binary(data)) => return Frame::Text(String::from_utf8_lossy(&data).into_owned()),
            Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
            Ok(Message::Close(_)) => {
                // Answer it, as bun does, and wait for the end.
                let _ = ws.flush();
                return Frame::Gone;
            }
            Err(tungstenite::Error::Io(err)) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                let _ = ws.flush();
            }
            Err(tungstenite::Error::Io(err)) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Frame::Gone,
        }
    }
}

/// `ws.close()`: a close frame with code 1000 and no reason, then the end of
/// the closing handshake, or of `patience`.
pub fn close(ws: &mut Ws, patience: Duration) {
    if ws.close(Some(CloseFrame { code: CloseCode::Normal, reason: "".into() })).is_err() {
        return;
    }
    let until = Instant::now() + patience;
    while !matches!(next(ws, until), Frame::Gone | Frame::Timeout) {}
}

/// Lets `ms` milliseconds pass with the connection served (pings answered,
/// frames read and dropped), as bun's event loop does while it waits.
pub fn idle(ws: &mut Ws, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while !matches!(next(ws, until), Frame::Timeout | Frame::Gone) {}
    // What is left of the time after the connection went.
    let now = Instant::now();
    if now < until {
        std::thread::sleep(until - now);
    }
}
