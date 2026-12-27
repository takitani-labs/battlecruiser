use std::io::{self, Cursor};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader, Chain};

pub struct Lines<R> {
    /// What another daemon read of it comes first.
    reader: BufReader<Chain<Cursor<Vec<u8>>, R>>,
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
    pub fn new(read: Vec<u8>, reader: R, limit: usize) -> Self {
        let reader = Cursor::new(read).chain(reader);
        Self {
            reader: BufReader::with_capacity(64 * 1024, reader),
            buf: vec![],
            size: 0,
            limit,
        }
    }

    /// With what was read and is not in a line yet. Of a line that is too long only the end is left, which means as little.
    pub fn leave(self) -> (Vec<u8>, R) {
        let mut read = if self.size > 0 { self.buf } else { vec![] };
        read.extend(self.reader.buffer());
        let (before, reader) = self.reader.into_inner().into_inner();
        read.extend(&before.get_ref()[before.position() as usize..]);
        (read, reader)
    }

    pub async fn next(&mut self) -> io::Result<Line> {
        self.read(|| {}, false).await
    }

    pub async fn read(&mut self, mut activity: impl FnMut(), fail_fast: bool) -> io::Result<Line> {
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
            activity();
            let n = bytes
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(bytes.len());
            let complete = n < bytes.len();
            self.size = self.size.saturating_add(n);
            if self.size <= self.limit {
                self.buf.extend_from_slice(&bytes[..n]);
            } else {
                if fail_fast {
                    return Ok(Line::Oversize(self.size));
                }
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
    let mut lines = Lines::new(vec![], reader, 6);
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

#[tokio::test]
async fn another_daemon_goes_on_in_the_middle_of_a_line() {
    use tokio::io::AsyncWriteExt;
    let (mut writer, reader) = tokio::io::duplex(32);
    writer.write_all(b"one\ntwo\nthr").await.unwrap();
    let mut lines = Lines::new(vec![], reader, 100);
    assert!(matches!(lines.next().await.unwrap(), Line::Text));
    let (read, reader) = lines.leave();
    assert_eq!(read, b"two\nthr");
    let mut lines = Lines::new(read, reader, 100);
    assert!(matches!(lines.next().await.unwrap(), Line::Text));
    assert_eq!(lines.buf, b"two");
    tokio::select! {
        biased;
        _ = lines.next() => panic!("Line ended early"),
        _ = std::future::ready(()) => {}
    }
    let (read, reader) = lines.leave();
    assert_eq!(read, b"thr");
    let mut lines = Lines::new(read, reader, 100);
    writer.write_all(b"ee\n").await.unwrap();
    assert!(matches!(lines.next().await.unwrap(), Line::Text));
    assert_eq!(lines.buf, b"three");
}
