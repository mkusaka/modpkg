//! HTTP deflate wraps the archive in one zlib stream. Check its end marker
//! even when all archive bytes have already been produced.
use flate2::{Decompress, FlushDecompress, Status};
use std::io::{self, BufRead, BufReader, Error, ErrorKind, Read};

struct Deflate<R> {
    input: BufReader<R>,
    decoder: Decompress,
    finished: bool,
}

impl<R: Read> Read for Deflate<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            let input = self.input.fill_buf()?;
            if self.finished {
                return if input.is_empty() {
                    Ok(0)
                } else {
                    Err(Error::new(ErrorKind::InvalidData, "trailing deflate data"))
                };
            }
            let before = (self.decoder.total_in(), self.decoder.total_out());
            let status = self
                .decoder
                .decompress(input, out, FlushDecompress::None)
                .map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
            let consumed = (self.decoder.total_in() - before.0) as usize;
            let written = (self.decoder.total_out() - before.1) as usize;
            self.input.consume(consumed);
            self.finished = status == Status::StreamEnd;
            if written != 0 {
                return Ok(written);
            }
            if consumed == 0 && !self.finished {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "incomplete deflate body",
                ));
            }
        }
    }
}

pub(super) fn decode(body: ureq::Body) -> ureq::Body {
    // Keep the wire bound as well as the decoded bound applied by each consumer.
    let wire = body.into_with_config().limit(256 * 1024 * 1024).reader();
    ureq::Body::builder().reader(Deflate {
        input: BufReader::new(wire),
        decoder: Decompress::new(true),
        finished: false,
    })
}
