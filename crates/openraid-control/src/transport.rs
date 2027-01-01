//! Transport-neutral framing, typed client, and in-process transport.

use std::fmt;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use crate::{ApiVersion, ControlService, Method, Request, Response};

/// Maximum size of one framed JSON message in either direction.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Result of serving one local connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    /// Peer authenticated and the connection was served until EOF.
    Served,
    /// Peer credentials did not match the allowed identity; connection closed.
    PeerRejected,
}

#[derive(Debug)]
pub enum TransportError {
    Io(std::io::Error),
    Protocol(String),
    Unavailable(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "transport I/O error: {error}"),
            Self::Protocol(message) => write!(formatter, "protocol error: {message}"),
            Self::Unavailable(message) => write!(formatter, "transport unavailable: {message}"),
        }
    }
}

impl std::error::Error for TransportError {}

impl From<std::io::Error> for TransportError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug)]
pub enum ClientError {
    Transport(TransportError),
    Protocol(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(error) => write!(formatter, "{error}"),
            Self::Protocol(message) => write!(formatter, "client protocol error: {message}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<TransportError> for ClientError {
    fn from(error: TransportError) -> Self {
        Self::Transport(error)
    }
}

/// Encode one UTF-8 JSON payload with a four-byte little-endian length prefix.
pub fn encode_frame(payload: &str) -> Result<Vec<u8>, TransportError> {
    let length = payload.len();
    if length == 0 || length > MAX_FRAME_BYTES {
        return Err(TransportError::Protocol(format!(
            "frame length {length} is outside 1..={MAX_FRAME_BYTES}"
        )));
    }
    let mut frame = Vec::with_capacity(4 + length);
    frame.extend_from_slice(&(length as u32).to_le_bytes());
    frame.extend_from_slice(payload.as_bytes());
    Ok(frame)
}

/// Read one length-prefixed UTF-8 JSON payload. A clean EOF before the first
/// byte returns `Ok(None)`; a truncated frame, zero/oversized length, or
/// non-UTF-8 payload is a protocol error.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<String>, TransportError> {
    let mut header = [0u8; 4];
    let mut read = 0usize;
    while read < header.len() {
        match reader.read(&mut header[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => {
                return Err(TransportError::Protocol(
                    "truncated frame header".to_string(),
                ));
            }
            Ok(count) => read += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(TransportError::Io(error)),
        }
    }
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 || length > MAX_FRAME_BYTES {
        return Err(TransportError::Protocol(format!(
            "invalid frame length {length}"
        )));
    }
    let mut payload = vec![0u8; length];
    reader
        .read_exact(&mut payload)
        .map_err(TransportError::Io)?;
    let text = String::from_utf8(payload)
        .map_err(|_| TransportError::Protocol("frame payload is not valid UTF-8".to_string()))?;
    Ok(Some(text))
}

/// Write one encoded frame and flush it.
pub fn write_frame<W: Write>(writer: &mut W, payload: &str) -> Result<(), TransportError> {
    let frame = encode_frame(payload)?;
    writer.write_all(&frame).map_err(TransportError::Io)?;
    writer.flush().map_err(TransportError::Io)
}

/// Client side of a request/response transport.
pub trait ClientTransport {
    /// Send one request JSON string and return one response JSON string.
    fn exchange(&mut self, request_json: &str) -> Result<String, TransportError>;
}

/// Typed client over any `ClientTransport`.
#[derive(Debug)]
pub struct ControlClient<T> {
    transport: T,
    next_id: u64,
}

impl<T: ClientTransport> ControlClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            next_id: 1,
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Send one typed method with a fresh correlation id and decode the
    /// response. A response with a mismatched id is a protocol error.
    pub fn call(&mut self, method: Method) -> Result<Response, ClientError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| ClientError::Protocol("request id space exhausted".to_string()))?;
        let request = Request {
            id,
            api: ApiVersion::CURRENT,
            method,
        };
        let request_json = serde_json::to_string(&request)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        let response_json = self.transport.exchange(&request_json)?;
        let response: Response = serde_json::from_str(&response_json)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        if response.id != id {
            return Err(ClientError::Protocol(format!(
                "response id {} does not match request id {id}",
                response.id
            )));
        }
        Ok(response)
    }
}

/// In-process transport backed by a shared `ControlService`.
#[derive(Clone)]
pub struct InProcessTransport {
    service: Arc<Mutex<ControlService>>,
}

impl InProcessTransport {
    pub fn new(service: Arc<Mutex<ControlService>>) -> Self {
        Self { service }
    }
}

impl ClientTransport for InProcessTransport {
    fn exchange(&mut self, request_json: &str) -> Result<String, TransportError> {
        let mut service = self
            .service
            .lock()
            .map_err(|_| TransportError::Unavailable("service lock poisoned".to_string()))?;
        Ok(service.handle_json(request_json))
    }
}
