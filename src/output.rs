use std::io::{self, Write};

use serde::Serialize;

/// Output formatting mode selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Human,
    Json,
}

/// Writes all bytes to `writer` and flushes, propagating I/O errors.
pub fn write_bytes(writer: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    writer.write_all(bytes)?;
    writer.flush()
}

/// Writes text followed by a trailing newline if not already terminated by one, and flushes.
pub fn write_line(writer: &mut dyn Write, text: &str) -> io::Result<()> {
    writer.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        writer.write_all(b"\n")?;
    }
    writer.flush()
}

/// Serializes `value` as JSON followed by a newline and writes it to `writer`.
pub fn write_json<T: Serialize + ?Sized>(writer: &mut dyn Write, value: &T) -> io::Result<()> {
    let mut buf =
        serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    buf.push(b'\n');
    write_bytes(writer, &buf)
}

/// Serializes `value` to a compact JSON string ending with a newline.
pub fn render_json<T: Serialize + ?Sized>(value: &T) -> io::Result<String> {
    let mut s = serde_json::to_string(value)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    s.push('\n');
    Ok(s)
}

/// Returns true if an `io::Error` represents a broken pipe.
pub fn is_broken_pipe(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::BrokenPipe
}

#[cfg(test)]
mod tests {
    use super::{is_broken_pipe, render_json, write_json, write_line};
    use serde::Serialize;
    use std::io::{self, Write};

    struct BrokenPipeWriter;

    impl Write for BrokenPipeWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[derive(Serialize)]
    struct Sample {
        ok: bool,
    }

    #[test]
    fn write_line_appends_single_newline() {
        let mut buf = Vec::new();
        write_line(&mut buf, "hello").expect("write");
        assert_eq!(buf, b"hello\n");

        let mut buf2 = Vec::new();
        write_line(&mut buf2, "hello\n").expect("write");
        assert_eq!(buf2, b"hello\n");
    }

    #[test]
    fn write_json_outputs_single_line_json() {
        let mut buf = Vec::new();
        write_json(&mut buf, &Sample { ok: true }).expect("write json");
        assert_eq!(buf, b"{\"ok\":true}\n");
    }

    #[test]
    fn render_json_returns_valid_json_with_newline() {
        let out = render_json(&Sample { ok: false }).expect("render");
        assert_eq!(out, "{\"ok\":false}\n");
    }

    #[test]
    fn broken_pipe_is_detected() {
        let mut writer = BrokenPipeWriter;
        let err = write_line(&mut writer, "data").expect_err("should fail");
        assert!(is_broken_pipe(&err));
    }
}
