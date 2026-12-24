use std::io;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

pub struct Lines<R> {
    reader: BufReader<R>,
    pub buf: Vec<u8>,
    size: usize,
    limit: usize,
}

pub enum Line {
    Text,
    Oversize(usize),
    Eof,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub fn new(reader: R, limit: usize) -> Self {
        Self {
            reader: BufReader::with_capacity(64 * 1024, reader),
            buf: vec![],
            size: 0,
            limit,
        }
    }

    pub async fn next(&mut self) -> io::Result<Line> {
        if self.size == 0 {
            self.buf.clear();
            self.buf.shrink_to(64 * 1024);
        }
        loop {
            // Cancellation may happen at fill_buf. Everything consumed so far lives on self.
            let bytes = self.reader.fill_buf().await?;
            if bytes.is_empty() {
                if self.size == 0 {
                    return Ok(Line::Eof);
                }
                break;
            }
            let n = bytes
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(bytes.len());
            let complete = n < bytes.len();
            self.size = self.size.saturating_add(n);
            if self.size <= self.limit {
                self.buf.extend_from_slice(&bytes[..n]);
            } else {
                self.buf = vec![];
            }
            self.reader.consume(n + usize::from(complete));
            if complete {
                break;
            }
        }
        let n = std::mem::take(&mut self.size);
        if self.buf.last() == Some(&b'\r') {
            self.buf.pop();
        }
        Ok(if n > self.limit {
            Line::Oversize(n)
        } else {
            Line::Text
        })
    }
}

#[tokio::test]
async fn interrupted_read_skips_only_the_oversized_line() {
    use tokio::io::AsyncWriteExt;
    let (mut writer, reader) = tokio::io::duplex(32);
    let mut lines = Lines::new(reader, 6);
    for start in ["abc", "def"] {
        writer.write_all(start.as_bytes()).await.unwrap();
        tokio::select! {
            biased;
            _ = lines.next() => panic!("Line ended early"),
            _ = std::future::ready(()) => {}
        }
    }
    writer.write_all(b"\n012345678\nok\r\ntail").await.unwrap();
    drop(writer);
    assert!(matches!(lines.next().await.unwrap(), Line::Text));
    assert_eq!(lines.buf, b"abcdef");
    assert!(matches!(lines.next().await.unwrap(), Line::Oversize(9)));
    assert_eq!(lines.buf.capacity(), 0);
    for text in ["ok", "tail"] {
        assert!(matches!(lines.next().await.unwrap(), Line::Text));
        assert_eq!(lines.buf, text.as_bytes());
    }
    assert!(matches!(lines.next().await.unwrap(), Line::Eof));
}
