use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::driver::Failure;
use crate::names;

#[derive(Default)]
pub(super) struct Options {
    pub(super) output: Option<PathBuf>,
    pub(super) native_links: Option<PathBuf>,
    pub(super) source_contract: names::SourceContractLimits,
    pub(super) target_census: super::target_census::Options,
    inputs: Vec<(Option<String>, PathBuf)>,
    self_check: bool,
}

impl Options {
    pub(super) fn validate_target_census(&self, source_analysis: bool) -> Result<(), Failure> {
        self.target_census
            .validate(source_analysis && self.output.is_none() && self.native_links.is_none())
    }

    pub(super) fn validates_source_graph(&self) -> bool {
        self.inputs.is_empty() && !self.self_check && self.output.is_none()
    }

    pub(super) fn parse(
        &mut self,
        option: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, Failure> {
        match option {
            b"--metadata-output" => {
                let value = args
                    .next()
                    .ok_or(Failure::Usage("expected a metadata output path"))?;
                if self.output.replace(value.into()).is_some() {
                    return Err(Failure::Usage(
                        "expected at most one --metadata-output option",
                    ));
                }
            }
            b"--native-links-output" => {
                let path = args
                    .next()
                    .ok_or(Failure::Usage("expected a native links output path"))?;
                if self.native_links.replace(path.into()).is_some() {
                    return Err(Failure::Usage(
                        "expected at most one --native-links-output option",
                    ));
                }
            }
            b"--extern" => {
                let value = args
                    .next()
                    .ok_or(Failure::Usage("expected ALIAS=FILE after --extern"))?;
                let bytes = value.as_encoded_bytes();
                let split = bytes
                    .iter()
                    .position(|&byte| byte == b'=')
                    .ok_or(Failure::Usage("expected ALIAS=FILE after --extern"))?;
                let (alias, path) = (&bytes[..split], &bytes[split + 1..]);
                let alias = std::str::from_utf8(alias)
                    .map_err(|_| Failure::Usage("invalid extern alias"))?;
                if !alias
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
                    || !alias
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    || alias == "_"
                    || path.is_empty()
                {
                    return Err(Failure::Usage("invalid extern alias or metadata path"));
                }
                // The split is at the ASCII '=' boundary of an OsString.
                let path = OsStr::from_bytes(path);
                self.inputs.push((Some(alias.into()), path.into()));
            }
            b"--dependency-metadata" => {
                let path = args
                    .next()
                    .ok_or(Failure::Usage("expected a dependency metadata path"))?;
                self.inputs.push((None, path.into()));
            }
            b"--metadata-self-check" => self.self_check = true,
            b"--export-census" | b"--target-intrinsics" => {
                self.target_census.parse(option, args)?;
            }
            _ => return self.parse_limit(option, args),
        }
        Ok(true)
    }

    fn parse_limit(
        &mut self,
        option: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, Failure> {
        let mut parts = option.splitn(2, |&byte| byte == b'=');
        let (slot, message) = match parts.next() {
            Some(b"--source-contract-work-limit") => (
                &mut self.source_contract.work,
                "--source-contract-work-limit requires a decimal u32",
            ),
            Some(b"--source-contract-attempted-bytes") => (
                &mut self.source_contract.attempted,
                "--source-contract-attempted-bytes requires a decimal u32",
            ),
            Some(b"--source-contract-retained-bytes") => (
                &mut self.source_contract.retained,
                "--source-contract-retained-bytes requires a decimal u32",
            ),
            _ => return Ok(false),
        };
        if slot.is_some() {
            return Err(Failure::Usage("duplicate source contract limit"));
        }
        let separate;
        let bytes = if let Some(value) = parts.next() {
            value
        } else {
            separate = args.next().ok_or(Failure::Usage(message))?;
            separate.as_encoded_bytes()
        };
        let value = std::str::from_utf8(bytes)
            .ok()
            .filter(|s| s.as_bytes().iter().all(u8::is_ascii_digit))
            .and_then(|s| s.parse().ok())
            .ok_or(Failure::Usage(message))?;
        *slot = Some(value);
        Ok(true)
    }

    pub(super) fn validate(
        &self,
        lowir: bool,
        library: bool,
        names_view: bool,
    ) -> Result<(), Failure> {
        if self.output.is_some() && !library {
            return Err(Failure::Usage("--metadata-output requires a LowIR library"));
        }
        if !lowir && !self.inputs.is_empty() {
            return Err(Failure::Usage("metadata inputs require --emit-lowir"));
        }
        if !lowir && self.native_links.is_some() {
            return Err(Failure::Usage("native link output requires --emit-lowir"));
        }
        if !lowir && !names_view && self.source_contract != names::SourceContractLimits::default() {
            return Err(Failure::Usage(
                "source contract limits require --emit-lowir or --emit-names",
            ));
        }
        if self.self_check && (!lowir || self.inputs.is_empty()) {
            return Err(Failure::Usage(
                "--metadata-self-check requires LowIR metadata inputs",
            ));
        }
        Ok(())
    }

    pub(super) fn load(
        &self,
        identity: Option<&names::LibraryIdentity>,
        source_client: bool,
    ) -> Result<Option<names::MetadataInputs>, Failure> {
        if self.inputs.is_empty() {
            return Ok(None);
        }
        names::MetadataInputs::load(
            &self.inputs,
            MetadataFile::open,
            identity.map(names::LibraryIdentity::crate_identity),
            self.self_check,
        )
        .map(Some)
        .map_err(|error| match error {
            names::MetadataLoadError::Version => Failure::MetadataVersion(if source_client {
                "unsupported source row version or defining edition"
            } else {
                "invalid metadata base profile"
            }),
            names::MetadataLoadError::Detail(detail) => Failure::Metadata(detail),
        })
    }
}

/// Retain the open descriptor so replacements of the path cannot redirect
/// lazy template reads. Detect edits to the original file as well.
pub(super) struct MetadataFile {
    offset: u64,
    file: File,
    length: u64,
    modified: Option<SystemTime>,
}

impl MetadataFile {
    fn open(path: &Path) -> io::Result<Box<dyn names::MetadataSource>> {
        Self::from_offset(File::open(path)?, 0)
    }

    pub(super) fn from_offset(
        mut file: File,
        offset: u64,
    ) -> io::Result<Box<dyn names::MetadataSource>> {
        let info = file.metadata()?;
        if offset > 0 {
            if offset >= info.len() {
                return Err(io::Error::other("truncated hosted metadata"));
            }
            io::Seek::seek(&mut file, io::SeekFrom::Start(offset))?;
        }
        let modified = if info.is_file() {
            info.modified().ok()
        } else {
            None
        };
        Ok(Box::new(Self {
            file,
            length: info.len(),
            offset,
            modified,
        }))
    }
}

impl names::MetadataSource for MetadataFile {
    fn length(&self) -> u64 {
        self.length - self.offset
    }

    fn indexed(&self) -> bool {
        self.modified.is_some()
    }

    fn prefix(&mut self, limit: u64, bytes: &mut Vec<u8>) -> io::Result<()> {
        (&mut self.file).take(limit).read_to_end(bytes)?;
        Ok(())
    }

    fn read_at(&self, start: u32, buffer: &mut [u8]) -> Result<(), &'static str> {
        self.file
            .read_exact_at(buffer, self.offset + u64::from(start))
            .map_err(|_| "truncated metadata payload")?;
        let info = self
            .file
            .metadata()
            .map_err(|_| "cannot inspect metadata file")?;
        if info.len() != self.length || info.modified().ok() != self.modified {
            return Err("metadata changed while reading a template");
        }
        Ok(())
    }
}
