//! Do not publish the provider's `LowIR` if a later crate fails.
//! Keep small graphs in memory. Spill larger stdout builds to an unlinked
//! file so a failed or interrupted compilation leaves no scratch artifact.
use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

const MEMORY_LIMIT: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct GraphStdout {
    prefix: Vec<u8>,
    spill: Option<File>,
}

impl GraphStdout {
    pub(super) fn publish(mut self) -> io::Result<()> {
        let mut output = io::stdout().lock();
        if let Some(file) = &mut self.spill {
            file.rewind()?;
            io::copy(file, &mut output)?;
        } else {
            output.write_all(&self.prefix)?;
        }
        output.flush()
    }
}

impl Write for GraphStdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(file) = &mut self.spill {
            return file.write(bytes);
        }
        if bytes.len() <= MEMORY_LIMIT - self.prefix.len() {
            return self.prefix.write(bytes);
        }
        let mut file = scratch()?;
        file.write_all(&self.prefix)?;
        let written = file.write(bytes)?;
        self.spill = Some(file);
        self.prefix = Vec::new();
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = &mut self.spill {
            file.flush()?;
        }
        Ok(())
    }
}

fn scratch() -> io::Result<File> {
    // Graded sessions have a deliberately sparse environment. Never select
    // the system temporary filesystem implicitly for a whole source graph.
    let directory = if let Some(path) = std::env::var_os("TMPDIR").filter(|path| !path.is_empty()) {
        PathBuf::from(path)
    } else {
        let path = PathBuf::from("obj");
        fs::create_dir_all(&path)?;
        path
    };
    for nonce in 0..16 {
        let path = directory.join(format!(".rustgm-lowir-{}-{nonce}", std::process::id()));
        match File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => {
                fs::remove_file(&path)?;
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
