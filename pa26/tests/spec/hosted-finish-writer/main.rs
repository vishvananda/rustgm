use std::io::{self, BufWriter, Write};
struct Writer<W: Write>(BufWriter<W>);

impl<W: Write> Writer<W> {
    fn new(out: W) -> Self {
        Self(BufWriter::new(out))
    }
    fn emit(&mut self) -> io::Result<()> {
        self.0.write_all(b"ok")
    }
    fn finish(mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn collect() -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut writer = Writer::new(&mut bytes);
    writer.emit().and_then(|()| writer.finish())?;
    #[cfg(wrong)]
    writer.emit()?;
    Ok(bytes)
}

fn main() {
    assert_eq!(collect().unwrap(), b"ok");
}
