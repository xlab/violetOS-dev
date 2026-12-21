//! Frames of the one connection that carries every pane (docs/specs/shell.md 8.3):
//! u8 type, u8 flags 0, u16 pane, u32 length, then the payload. Little-endian.

pub const HELLO: u8 = 0x01;
pub const OPEN: u8 = 0x02;
pub const OPENED: u8 = 0x03;
pub const DATA: u8 = 0x04;
pub const RESIZE: u8 = 0x05;
pub const SIGNAL: u8 = 0x06;
pub const CLOSE: u8 = 0x07;
pub const EXIT: u8 = 0x08;
pub const PING: u8 = 0x09;
pub const CREDIT: u8 = 0x0a;
pub const HOSTREQ: u8 = 0x0b;

pub const MAX_PAYLOAD: usize = 4096;
/// Bytes of DATA a pane may send beyond what CREDIT returned.
pub const WINDOW: usize = 131_072;

const HEADER: usize = 8;
const MAGIC: u32 = u32::from_le_bytes(*b"VSH1");
const VERSION: u16 = 1;

#[derive(Debug, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub pane: u16,
    pub payload: Vec<u8>,
}

/// Appends a frame to `out`.
pub fn put(out: &mut Vec<u8>, kind: u8, pane: u16, payload: &[u8]) {
    debug_assert!(payload.len() <= MAX_PAYLOAD);
    out.extend_from_slice(&[kind, 0]);
    out.extend_from_slice(&pane.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
}

impl Decoder {
    /// The whole frames in what came so far. Err: the other end does not speak this protocol.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, String> {
        self.pending.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut at = 0;
        while let Some(header) = self.pending.get(at..at + HEADER) {
            let length = u32_at(header, 4).unwrap() as usize;
            if length > MAX_PAYLOAD {
                return Err(format!("a frame of {length} bytes"));
            }
            let Some(payload) = self.pending.get(at + HEADER..at + HEADER + length) else { break };
            frames.push(Frame { kind: header[0], pane: u16_at(header, 2).unwrap(), payload: payload.to_vec() });
            at += HEADER + length;
        }
        self.pending.drain(..at);
        Ok(frames)
    }
}

pub fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().unwrap()))
}

pub fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().unwrap()))
}

pub fn hello(pid: u32, banner: &str) -> Vec<u8> {
    let mut payload = MAGIC.to_le_bytes().to_vec();
    payload.extend_from_slice(&(VERSION as u32).to_le_bytes());
    payload.extend_from_slice(&pid.to_le_bytes());
    payload.extend_from_slice(banner.as_bytes());
    payload
}

pub fn is_hello(payload: &[u8]) -> bool {
    u32_at(payload, 0) == Some(MAGIC) && u16_at(payload, 4) == Some(VERSION)
}

#[derive(Debug, PartialEq)]
pub struct Open {
    pub cols: u16,
    pub rows: u16,
    pub term: String,
    /// One command line to run instead of a session.
    pub command: Option<String>,
}

pub fn open(payload: &[u8]) -> Option<Open> {
    let text = |at: usize| {
        let length = u16_at(payload, at)? as usize;
        let bytes = payload.get(at + 2..at + 2 + length)?;
        Some((String::from_utf8_lossy(bytes).into_owned(), at + 2 + length))
    };
    let (term, end) = text(4)?;
    let command = if end == payload.len() { None } else { Some(text(end)?.0).filter(|line| !line.is_empty()) };
    Some(Open { cols: u16_at(payload, 0)?, rows: u16_at(payload, 2)?, term, command })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_any_split() {
        let mut wire = Vec::new();
        put(&mut wire, DATA, 0x1234, b"hello");
        put(&mut wire, PING, 0, &[]);
        put(&mut wire, DATA, 65535, &[7; MAX_PAYLOAD]);
        let whole = Decoder::default().push(&wire).unwrap();
        assert_eq!(whole.len(), 3);
        assert_eq!(whole[0], Frame { kind: DATA, pane: 0x1234, payload: b"hello".to_vec() });
        for size in [1, 3, 7, 8, 9, 4095] {
            let mut decoder = Decoder::default();
            let frames: Vec<Frame> = wire.chunks(size).flat_map(|part| decoder.push(part).unwrap()).collect();
            assert_eq!(frames, whole, "in pieces of {size}");
        }
    }

    #[test]
    fn a_length_over_the_limit_ends_the_connection() {
        let mut wire = Vec::new();
        put(&mut wire, PING, 0, &[]);
        wire.extend_from_slice(&[DATA, 0, 1, 0, 1, 16, 0, 0]);
        assert!(Decoder::default().push(&wire).is_err());
    }

    #[test]
    fn open_with_and_without_a_command() {
        let mut payload = vec![80, 0, 24, 0, 5, 0];
        payload.extend_from_slice(b"xterm");
        let plain = open(&payload).unwrap();
        assert_eq!((plain.cols, plain.rows, plain.term.as_str(), plain.command), (80, 24, "xterm", None));

        let with = |tail: &[u8]| open(&[payload.as_slice(), tail].concat());
        assert_eq!(with(&[0, 0]).unwrap().command, None);
        assert_eq!(with(b"\x02\0ls").unwrap().command.as_deref(), Some("ls"));
        assert_eq!(with(b"\x03\0ls"), None, "a command shorter than its length");
        assert_eq!(open(&payload[..9]), None);
    }
}
