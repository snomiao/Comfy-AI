//! The two connections the client commands make: one HTTP GET (`pair`) and
//! the WebSocket to the daemon's /ctl (everything else). Plain TCP to this
//! machine only (see url.rs).

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tungstenite::{Message, WebSocket};

use crate::url::Address;

/// A response as fetch() hands it over, where it is that simple.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub enum Get {
    /// Nothing reached the server: no connection, or the request could not
    /// be sent whole.
    Unreachable,
    /// A whole response this port reads as bun would.
    Answer(Response),
    /// A whole response fetch() treats otherwise: a redirect (fetch follows
    /// it), a status without a body, an encoded or chunked body, two
    /// lengths, or bytes that are not HTTP.
    Unusual,
    /// The request was sent, and the connection ended or failed before the
    /// whole response had come.
    Broken,
}

/// GET `path` from the server at `address`, with the connection closed after
/// the answer. The answer ends at its Content-Length, or else where the
/// server closes the connection.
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
    // A request that did not go out whole cannot have been answered.
    if stream.write_all(request.as_bytes()).is_err() {
        return Get::Unreachable;
    }
    let mut raw = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut head: Option<(usize, u16, Option<usize>)> = None;
    loop {
        if head.is_none() {
            match parse_head(&raw) {
                Head::Partial => {}
                Head::Unusual => return Get::Unusual,
                Head::Complete { size, status, length } => head = Some((size, status, length)),
            }
        }
        if let Some((size, status, Some(length))) = head {
            if raw.len() >= size + length {
                raw.truncate(size + length);
                raw.drain(..size);
                return Get::Answer(Response { status, body: raw });
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Get::Broken,
        }
    }
    match head {
        Some((size, status, None)) => {
            raw.drain(..size);
            Get::Answer(Response { status, body: raw })
        }
        // Short of its length, or of the end of its head.
        _ => Get::Broken,
    }
}

enum Head {
    Partial,
    Unusual,
    Complete { size: usize, status: u16, length: Option<usize> },
}

fn parse_head(raw: &[u8]) -> Head {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut response = httparse::Response::new(&mut headers);
    let size = match response.parse(raw) {
        Ok(httparse::Status::Complete(size)) => size,
        Ok(httparse::Status::Partial) => return Head::Partial,
        Err(_) => return Head::Unusual,
    };
    let Some(status) = response.code else { return Head::Unusual };
    if !matches!(status, 200..=203 | 206..=299 | 400..=599) {
        return Head::Unusual;
    }
    let mut length = None;
    for header in response.headers.iter() {
        let name = header.name.to_ascii_lowercase();
        let Ok(value) = std::str::from_utf8(header.value) else { return Head::Unusual };
        match name.as_str() {
            "content-length" => {
                let Ok(n) = value.trim().parse::<usize>() else { return Head::Unusual };
                if length.is_some() {
                    return Head::Unusual;
                }
                length = Some(n);
            }
            // fetch decodes these; nothing here does.
            "transfer-encoding" | "content-encoding" => return Head::Unusual,
            _ => {}
        }
    }
    Head::Complete { size, status, length }
}

pub type Ws = WebSocket<TcpStream>;

/// Opens the WebSocket, or `None` where bun's would fire `error` (no
/// connection, a refused upgrade, a broken handshake).
pub fn connect(address: &Address, url: &str) -> Option<Ws> {
    let stream = TcpStream::connect((address.host.as_str(), address.port_or_default())).ok()?;
    let _ = stream.set_nodelay(true);
    let config = WebSocketConfig::default().max_message_size(Some(BUN_MAX_MESSAGE)).max_frame_size(Some(BUN_MAX_MESSAGE));
    let (ws, _) = tungstenite::client::client_with_config(url, stream, Some(config)).ok()?;
    Some(ws)
}

/// The largest message bun's WebSocket client takes (bun 1.4.0 and 1.4.4):
/// 128 MiB. Above it, bun 1.4.0 drops the connection without a close frame
/// (its own close event says 1009 "Message too big") and fires no `error`;
/// bun 1.4.4 fires `error`.
const BUN_MAX_MESSAGE: usize = 128 << 20;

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
    /// A message over bun's limit (`BUN_MAX_MESSAGE`).
    TooBig,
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
            Err(tungstenite::Error::Capacity(_)) => return Frame::TooBig,
            Err(_) => return Frame::Gone,
        }
    }
}

/// What bun 1.4.0's client does after a message over its limit: the
/// connection goes, with no close frame.
pub fn drop_connection(ws: &mut Ws) {
    let _ = ws.get_mut().shutdown(std::net::Shutdown::Both);
}

/// `ws.close()`: a close frame with code 1000 and no reason, then the end of
/// the closing handshake, or of `patience`.
pub fn close(ws: &mut Ws, patience: Duration) {
    if ws.close(Some(CloseFrame { code: CloseCode::Normal, reason: "".into() })).is_err() {
        return;
    }
    let until = Instant::now() + patience;
    while !matches!(next(ws, until), Frame::Gone | Frame::Timeout | Frame::TooBig) {}
}

/// Lets `ms` milliseconds pass with the connection served (pings answered,
/// frames read and dropped), as bun's event loop does while it waits.
pub fn idle(ws: &mut Ws, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while !matches!(next(ws, until), Frame::Timeout | Frame::Gone | Frame::TooBig) {}
    // What is left of the time after the connection went.
    let now = Instant::now();
    if now < until {
        std::thread::sleep(until - now);
    }
}
