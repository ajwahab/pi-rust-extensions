//! Process stdio for `Extension::run`. tokio's `Stdin` and `Stdout` hand each read and write to a
//! blocking-pool thread, which adds thread wakeups to every protocol round trip. Here a reader
//! thread waits in `read` and passes chunks on, and writes go straight to the pipe.

use std::io::{self, Read, Write};
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;

const CHUNK: usize = 64 * 1024;

/// Bytes a dedicated thread read from `source`, as an `AsyncRead`. EOF when the source ends.
pub(crate) struct ThreadReader {
    chunks: mpsc::UnboundedReceiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    offset: usize,
}

pub(crate) fn spawn_reader<R: Read + Send + 'static>(mut source: R) -> io::Result<ThreadReader> {
    let (tx, chunks) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("pi-ext-stdin".into())
        .spawn(move || {
            let mut buf = vec![0; CHUNK];
            loop {
                let chunk = match source.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => Ok(buf[..n].to_vec()),
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => Err(err),
                };
                let failed = chunk.is_err();
                if tx.send(chunk).is_err() || failed {
                    return;
                }
            }
        })?;
    Ok(ThreadReader {
        chunks,
        pending: Vec::new(),
        offset: 0,
    })
}

impl AsyncRead for ThreadReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while this.offset == this.pending.len() {
            match ready!(this.chunks.poll_recv(cx)) {
                Some(Ok(chunk)) => {
                    this.pending = chunk;
                    this.offset = 0;
                }
                Some(Err(err)) => return Poll::Ready(Err(err)),
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = buf.remaining().min(this.pending.len() - this.offset);
        buf.put_slice(&this.pending[this.offset..this.offset + n]);
        this.offset += n;
        Poll::Ready(Ok(()))
    }
}

/// Synchronous writes to `sink`. pi drains extension stdout continuously, so a full pipe only
/// blocks briefly; the runtime's other worker keeps serving meanwhile.
pub(crate) struct DirectWriter<W>(pub(crate) W);

impl<W: Write + Unpin> AsyncWrite for DirectWriter<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(self.0.write_all(buf).map(|()| buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.0.flush())
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.0.flush())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Returns each slice once, then EOF, like a pipe that delivers writes in pieces.
    struct Pieces(Vec<Vec<u8>>);

    impl Read for Pieces {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                return Ok(0);
            }
            let piece = self.0.remove(0);
            buf[..piece.len()].copy_from_slice(&piece);
            Ok(piece.len())
        }
    }

    #[tokio::test]
    async fn lines_split_across_reads_arrive_whole_then_eof() {
        let pieces = vec![
            b"{\"a\":".to_vec(),
            b"1}\n{\"b\"".to_vec(),
            b":2}\n".to_vec(),
        ];
        let mut lines = BufReader::new(spawn_reader(Pieces(pieces)).unwrap()).lines();
        assert_eq!(lines.next_line().await.unwrap().unwrap(), r#"{"a":1}"#);
        assert_eq!(lines.next_line().await.unwrap().unwrap(), r#"{"b":2}"#);
        assert!(lines.next_line().await.unwrap().is_none());
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("pipe broke"))
        }
    }

    #[tokio::test]
    async fn a_read_error_reaches_the_reader() {
        let mut lines = BufReader::new(spawn_reader(Broken).unwrap()).lines();
        assert_eq!(
            lines.next_line().await.unwrap_err().to_string(),
            "pipe broke"
        );
    }

    #[tokio::test]
    async fn writes_and_flushes_go_to_the_sink() {
        let mut out = DirectWriter(Vec::new());
        out.write_all(b"one\n").await.unwrap();
        out.flush().await.unwrap();
        out.write_all(b"two\n").await.unwrap();
        assert_eq!(out.0, b"one\ntwo\n");
    }
}
