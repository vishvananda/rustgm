//! Indexed source artifacts keep template bytes after the admission data.
//! Offsets are file-relative, including when the compiler publishes the
//! producer's two buffers directly to the next source build.
use super::*;
use std::fs::File;
use std::os::unix::fs::FileExt;

const LENGTH: usize = MAGIC.len() + 2;
const PREAMBLE: usize = LENGTH + 4;
const PAGE: usize = 64;
type Slot = OnceLock<WireResult<Box<[u8]>>>;

pub(super) enum Payloads {
    // Legacy files and full proof replay use a single resident image.
    Resident,
    Memory(Vec<u8>, Vec<u8>),
    File(Box<Source>),
}

pub(super) struct Source {
    file: File,
    length: u64,
    modified: std::time::SystemTime,
    pages: Vec<OnceLock<Box<[Slot]>>>,
}

impl Source {
    fn read(&self, start: u32, buffer: &mut [u8]) -> WireResult<()> {
        self.file
            .read_exact_at(buffer, start.into())
            .map_err(|_| "truncated metadata payload")?;
        let metadata = self
            .file
            .metadata()
            .map_err(|_| "cannot inspect metadata file")?;
        if metadata.len() != self.length || metadata.modified().ok() != Some(self.modified) {
            return Err("metadata changed while reading a template");
        }
        Ok(())
    }

    fn get(&self, id: usize, range: &Range<u32>) -> WireResult<&[u8]> {
        let page = self.pages[id / PAGE].get_or_init(|| (0..PAGE).map(|_| Slot::new()).collect());
        match page[id % PAGE].get_or_init(|| {
            let mut bytes = vec![0; range.len()];
            self.read(range.start, &mut bytes)?;
            Ok(bytes.into_boxed_slice())
        }) {
            Ok(bytes) => Ok(bytes),
            Err(message) => Err(message),
        }
    }
}

impl Payloads {
    pub(super) fn validate(
        &mut self,
        prefix: usize,
        resident: usize,
        rows: usize,
        end: u32,
    ) -> WireResult<()> {
        let length = match self {
            Self::Resident => resident,
            Self::Memory(bodies, inline) => prefix + bodies.len() + inline.len(),
            Self::File(source) => {
                source.pages.resize_with(rows.div_ceil(PAGE), OnceLock::new);
                source.length as usize
            }
        };
        if end as usize != length {
            return Err("metadata template directory disagrees with file length");
        }
        Ok(())
    }
}

impl Artifact {
    pub(super) fn payload(&self, id: usize, range: &Range<u32>) -> WireResult<Reader<'_>> {
        let bytes = match &self.payloads {
            Payloads::Resident => return Ok(self.row(range)),
            Payloads::File(source) => source.get(id, range)?,
            Payloads::Memory(bodies, inline) => {
                let start = range.start as usize - self.bytes.len();
                if id < self.bodies.len() {
                    bodies.get(start..start + range.len())
                } else {
                    let start = start
                        .checked_sub(bodies.len())
                        .ok_or("invalid metadata inline offset")?;
                    inline.get(start..start + range.len())
                }
                .ok_or("invalid metadata payload offset")?
            }
        };
        Ok(Reader::new(bytes))
    }

    // Inputs with the same crate identity still require exact byte equality.
    pub(super) fn same_file(&self, other: &Self) -> WireResult<bool> {
        if self.bytes != other.bytes {
            return Ok(false);
        }
        for (id, range) in self
            .bodies
            .iter()
            .map(|row| &row.bytes)
            .chain(self.inline.iter().map(|row| &row.bytes))
            .chain(&self.proofs)
            .enumerate()
        {
            if self.payload(id, range)?.remaining() != other.payload(id, range)?.remaining() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn read_file(
    path: &std::path::Path,
    verify: bool,
) -> std::result::Result<Artifact, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let info = file.metadata().map_err(|error| error.to_string())?;
    let length = info.len();
    if length > u64::from(u32::MAX) {
        return Err("metadata exceeds maximum supported size".into());
    }
    let mut preamble = [0; PREAMBLE];
    let mut payloads = Payloads::Resident;
    let mut limit = u64::from(u32::MAX) + 1;
    if !verify
        && info.is_file()
        && length >= PREAMBLE as u64
        && let Ok(modified) = info.modified()
        && file.read_exact_at(&mut preamble, 0).is_ok()
        && preamble.starts_with(MAGIC)
        && preamble[MAGIC.len()..LENGTH] == wire::INDEXED_VERSION.to_le_bytes()
    {
        limit = u32::from_le_bytes(preamble[LENGTH..].try_into().unwrap()).into();
        if !(PREAMBLE as u64..=length).contains(&limit) {
            return Err("invalid metadata directory length".into());
        }
        payloads = Payloads::File(Box::new(Source {
            file: file.try_clone().map_err(|error| error.to_string())?,
            length,
            modified,
            pages: Vec::new(),
        }));
    }
    let mut bytes = Vec::with_capacity(limit.min(length).min(64 << 20) as usize);
    (&mut file)
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if matches!(payloads, Payloads::File(_))
        && (bytes.len() as u64 != limit || !bytes.starts_with(&preamble))
    {
        return Err("metadata changed while reading directory".into());
    }
    Artifact::read(bytes, payloads).map_err(str::to_owned)
}

impl MetadataOutput {
    pub(in crate::names) fn seal_directory(&mut self) -> WireResult<()> {
        if self.payloads.is_some() {
            let size =
                u32::try_from(self.tail.0.len()).map_err(|_| "oversized metadata directory")?;
            self.tail.0[LENGTH..PREAMBLE].copy_from_slice(&size.to_le_bytes());
        }
        Ok(())
    }

    pub(super) fn into_artifact(self) -> WireResult<Artifact> {
        if let Some((bodies, inline)) = self.payloads {
            return Artifact::read(self.tail.0, Payloads::Memory(bodies, inline));
        }
        let size = self.sections.iter().map(Vec::len).sum::<usize>() + self.tail.0.len();
        let mut bytes = Vec::with_capacity(size);
        self.write(&mut bytes).unwrap();
        Artifact::read(bytes, Payloads::Resident)
    }
}
