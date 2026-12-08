use std::io;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

/// Reads objects from the newline-delimited transport. Blank lines are ignored.
/// A malformed line or a non-object ends the channel, as does EOF.
pub struct LineReader<R> {
    input: R,
    line: Vec<u8>,
    closed: bool,
}

impl<R: AsyncBufRead + Unpin> LineReader<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            line: Vec::new(),
            closed: false,
        }
    }

    /// The partial line stays buffered if the read is cancelled.
    pub async fn read(&mut self) -> io::Result<Option<Value>> {
        while !self.closed {
            let count = self.input.read_until(b'\n', &mut self.line).await?;
            if self.line.is_empty() && count == 0 {
                break;
            }
            if self.line.iter().all(u8::is_ascii_whitespace) {
                self.line.clear();
                continue;
            }
            let value = serde_json::from_slice::<Value>(&self.line).ok();
            self.line.clear();
            if let Some(value) = value.filter(Value::is_object) {
                return Ok(Some(value));
            }
            break;
        }
        self.closed = true;
        Ok(None)
    }
}

/// Write one complete frame. Use a single writer per transport.
pub async fn write_line<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}
