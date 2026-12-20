//! One hosted library. The small, length-prefixed recipe and graph facts
//! precede the optional native object and the PA32 metadata. The latter
//! occupies the tail so its offsets are relative to the same image whether
//! a consumer opens an rmeta, an rlib or an installed sysroot crate.
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::metadata_options::MetadataFile;
use super::{Failure, names};
use crate::fasthash::HashMap;

const MAGIC: &[u8] = b"rustgm-library/1\n";

#[derive(Clone, Default)]
pub(super) struct Libraries {
    pub(super) imports: HashMap<String, Image>,
    pub(super) installed_objects: Vec<PathBuf>,
    pub(super) export: Export,
    pub(super) lowir: bool,
}

#[derive(Clone, Default)]
pub(super) enum Export {
    #[default]
    None,
    /// Keep the final library for the caller to package at Cargo's paths.
    Crate,
    /// Install a checked image for every new crate of a sysroot build.
    Sysroot(PathBuf),
}

pub(super) struct Publication {
    pub(super) metadata: names::MetadataOutput,
    pub(super) header: Vec<u8>,
    pub(super) object: Vec<u8>,
}

impl Publication {
    pub(super) fn generation(&self, recipe: &str) -> u64 {
        // Cargo pipelines metadata to another library before that library
        // ever sees the archive. Both files must identify the same output,
        // even when the crate and -C metadata did not change on rebuild.
        crate::fasthash::Build.hash_one((
            recipe,
            &self.header,
            self.metadata.hosted_fingerprint(),
            &self.object,
        ))
    }

    /// Publish the metadata file and the archive independently. A Cargo
    /// check never needs to read or generate native code.
    pub(super) fn write(
        &self,
        path: &Path,
        recipe: &str,
        generation: u64,
        link: bool,
    ) -> io::Result<()> {
        let mut partial = path.as_os_str().to_owned();
        partial.push(".rustgm-partial");
        let mut out = BufWriter::new(File::create(&partial)?);
        let object = if link { self.object.as_slice() } else { &[] };
        let length = |size: usize| {
            u32::try_from(size)
                .map_err(|_| io::Error::other("hosted library exceeds the format limit"))
        };
        out.write_all(MAGIC)?;
        out.write_all(&generation.to_le_bytes())?;
        for size in [recipe.len(), self.header.len(), object.len()] {
            out.write_all(&length(size)?.to_le_bytes())?;
        }
        out.write_all(recipe.as_bytes())?;
        out.write_all(&self.header)?;
        out.write_all(object)?;
        self.metadata.write(&mut out)?;
        out.flush()?;
        std::fs::rename(partial, path)
    }
}

struct Directory {
    generation: u64,
    recipe: u32,
    header: u32,
    object: u32,
}

impl Directory {
    fn read(file: &mut File) -> io::Result<Self> {
        let mut magic = [0; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if magic != MAGIC {
            return Err(io::Error::other("unsupported RustGM library format"));
        }
        let mut generation = [0; 8];
        file.read_exact(&mut generation)?;
        let mut size = || {
            let mut word = [0; 4];
            file.read_exact(&mut word)?;
            Ok::<_, io::Error>(u32::from_le_bytes(word))
        };
        let directory = Self {
            generation: u64::from_le_bytes(generation),
            recipe: size()?,
            header: size()?,
            object: size()?,
        };
        if directory.metadata_start() >= file.metadata()?.len() {
            return Err(io::Error::other("truncated RustGM library"));
        }
        Ok(directory)
    }

    fn object_start(&self) -> u64 {
        MAGIC.len() as u64 + 20 + u64::from(self.recipe) + u64::from(self.header)
    }

    fn metadata_start(&self) -> u64 {
        self.object_start() + u64::from(self.object)
    }
}

/// A reference to a compiled unit. Recheck the generation on open in
/// case Cargo replaced the file between dependency discovery and use.
#[derive(Clone)]
pub(super) struct Image {
    path: PathBuf,
    pub(super) generation: Option<u64>,
    link: bool,
}

impl Image {
    pub(super) fn installed(path: PathBuf) -> Self {
        Self {
            path,
            generation: None,
            link: false,
        }
    }
}

/// Procedural macro hosts have just a recipe. Rust libraries carry their
/// recipe in the directory, so dependency traversal need not read the image.
pub(super) fn recipe(path: &Path, link: bool) -> io::Result<(String, Option<Image>)> {
    let mut file = File::open(path)?;
    let mut magic = [0; MAGIC.len()];
    file.read_exact(&mut magic)?;
    file.rewind()?;
    let mut text = String::new();
    if magic != MAGIC {
        file.read_to_string(&mut text)?;
        return Ok((text, None));
    }
    let directory = Directory::read(&mut file)?;
    file.take(directory.recipe.into())
        .read_to_string(&mut text)?;
    let mut image = path.to_owned();
    if link && directory.object == 0 {
        image.set_extension("rlib");
        let archive = Directory::read(&mut File::open(&image)?)?;
        if archive.object == 0 || archive.generation != directory.generation {
            return Err(io::Error::other(
                "missing or mismatched RustGM library object",
            ));
        }
    }
    Ok((
        text,
        Some(Image {
            path: image,
            generation: Some(directory.generation),
            link,
        }),
    ))
}

pub(super) struct Input {
    pub(super) header: Vec<u8>,
    pub(super) metadata: Box<dyn names::MetadataSource>,
    pub(super) object: Option<Object>,
}

pub(super) struct Object {
    file: File,
    start: u64,
    length: u32,
}

impl Object {
    pub(super) fn copy_to(&mut self, path: &Path) -> io::Result<()> {
        let mut out = File::create(path)?;
        self.file.seek(SeekFrom::Start(self.start))?;
        let size = u64::from(self.length);
        if io::copy(&mut (&mut self.file).take(size), &mut out)? != size {
            return Err(io::Error::other("truncated library object"));
        }
        Ok(())
    }
}

impl Input {
    pub(super) fn open(image: &Image) -> Result<Self, Failure> {
        let path = &image.path;
        Self::read(image)
            .map_err(|error| Failure::Metadata(format!("cannot load {}: {error}", path.display())))
    }

    fn read(image: &Image) -> io::Result<Self> {
        let mut file = File::open(&image.path)?;
        let directory = Directory::read(&mut file)?;
        if image
            .generation
            .is_some_and(|expected| expected != directory.generation)
        {
            return Err(io::Error::other("library changed during compilation"));
        }
        if image.link && directory.object == 0 {
            return Err(io::Error::other("missing library object"));
        }
        file.seek(SeekFrom::Current(i64::from(directory.recipe)))?;
        let mut header = Vec::new();
        (&mut file)
            .take(directory.header.into())
            .read_to_end(&mut header)?;
        let object = if image.link {
            Some(Object {
                file: file.try_clone()?,
                start: directory.object_start(),
                length: directory.object,
            })
        } else {
            None
        };
        let metadata = MetadataFile::from_offset(file, directory.metadata_start())?;
        Ok(Self {
            header,
            metadata,
            object,
        })
    }
}
