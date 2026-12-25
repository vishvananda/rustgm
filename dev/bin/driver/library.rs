//! One hosted library. The small, length-prefixed recipe and graph facts
//! precede the optional native object section and the PA32 metadata. The latter
//! occupies the tail so its offsets are relative to the same image whether
//! a consumer opens an rmeta, an rlib or an installed sysroot crate.
//!
//! Compatibility boundary:
//! - `rustgm-library/1\n` carries either metadata only (`object == 0`) or a
//!   single raw ELF relocatable object (`object > 0`).
//! - `rustgm-library/2\n` carries an explicit multi-object directory
//!   (`[count: u32, len_0: u32, ..., len_{count-1}: u32]` followed by `count`
//!   contiguous ELF objects, `count >= 2`). Older v1-only consumers reject v2
//!   immediately at magic check rather than mistaking the directory for an ELF.
//!   All object counts and ranges are validated once at directory admission.
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::metadata_options::MetadataFile;
use super::{Failure, names};
use crate::fasthash::HashMap;

const MAGIC_V1: &[u8; 17] = b"rustgm-library/1\n";
const MAGIC_V2: &[u8; 17] = b"rustgm-library/2\n";
const HEADER_LEN: u64 = MAGIC_V1.len() as u64 + 20;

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
    pub(super) objects: Vec<Vec<u8>>,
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
            &self.objects,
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
        let length = |size: usize| {
            u32::try_from(size)
                .map_err(|_| io::Error::other("hosted library exceeds the format limit"))
        };
        let multi = link && self.objects.len() > 1;
        let object_bytes = if !link || self.objects.is_empty() {
            0
        } else if !multi {
            self.objects[0].len()
        } else {
            let table = self
                .objects
                .len()
                .checked_add(1)
                .and_then(|words| words.checked_mul(4))
                .ok_or_else(|| io::Error::other("hosted library exceeds the format limit"))?;
            let mut total = table;
            for object in &self.objects {
                if object.is_empty() {
                    return Err(io::Error::other("empty CGU object in hosted library"));
                }
                total = total
                    .checked_add(object.len())
                    .ok_or_else(|| io::Error::other("hosted library exceeds the format limit"))?;
            }
            total
        };
        out.write_all(if multi { MAGIC_V2 } else { MAGIC_V1 })?;
        out.write_all(&generation.to_le_bytes())?;
        for size in [recipe.len(), self.header.len(), object_bytes] {
            out.write_all(&length(size)?.to_le_bytes())?;
        }
        out.write_all(recipe.as_bytes())?;
        out.write_all(&self.header)?;
        if link && self.objects.len() == 1 {
            out.write_all(&self.objects[0])?;
        } else if multi {
            out.write_all(&length(self.objects.len())?.to_le_bytes())?;
            for object in &self.objects {
                out.write_all(&length(object.len())?.to_le_bytes())?;
            }
            for object in &self.objects {
                out.write_all(object)?;
            }
        }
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
    object_slices: Vec<(u64, u32)>,
}

fn read_word(file: &mut File) -> io::Result<u32> {
    let mut word = [0; 4];
    file.read_exact(&mut word)?;
    Ok(u32::from_le_bytes(word))
}

impl Directory {
    fn read(file: &mut File) -> io::Result<Self> {
        let mut magic = [0; MAGIC_V1.len()];
        file.read_exact(&mut magic)?;
        let multi = match &magic {
            m if m == MAGIC_V1 => false,
            m if m == MAGIC_V2 => true,
            _ => return Err(io::Error::other("unsupported RustGM library format")),
        };
        let mut generation = [0; 8];
        file.read_exact(&mut generation)?;
        let recipe = read_word(file)?;
        let header = read_word(file)?;
        let object = read_word(file)?;
        let object_start = HEADER_LEN
            .checked_add(u64::from(recipe))
            .and_then(|pos| pos.checked_add(u64::from(header)))
            .ok_or_else(|| io::Error::other("RustGM library section offset overflow"))?;
        let metadata_start = object_start
            .checked_add(u64::from(object))
            .ok_or_else(|| io::Error::other("RustGM library object section overflow"))?;
        let file_len = file.metadata()?.len();
        if metadata_start >= file_len {
            return Err(io::Error::other("truncated RustGM library"));
        }
        let object_slices = if multi {
            Self::read_v2_objects(file, object_start, object)?
        } else if object == 0 {
            Vec::new()
        } else {
            vec![(object_start, object)]
        };
        Ok(Self {
            generation: u64::from_le_bytes(generation),
            recipe,
            header,
            object,
            object_slices,
        })
    }

    /// Validate all object counts and byte ranges once at directory admission.
    fn read_v2_objects(file: &mut File, start: u64, length: u32) -> io::Result<Vec<(u64, u32)>> {
        if length < 4 {
            return Err(io::Error::other("truncated multi-object library header"));
        }
        file.seek(SeekFrom::Start(start))?;
        let count = read_word(file)?;
        if count < 2 {
            return Err(io::Error::other(
                "multi-object library requires at least two objects",
            ));
        }
        let table_bytes = u64::from(count)
            .checked_add(1)
            .and_then(|words| words.checked_mul(4))
            .ok_or_else(|| io::Error::other("multi-object directory table overflow"))?;
        if table_bytes > u64::from(length) {
            return Err(io::Error::other("truncated multi-object library directory"));
        }
        let count_usize =
            usize::try_from(count).map_err(|_| io::Error::other("multi-object count overflow"))?;
        let mut raw_sizes = vec![0u8; count_usize * 4];
        file.read_exact(&mut raw_sizes)?;
        let end = start + u64::from(length);
        let mut cursor = start + table_bytes;
        let mut slices = Vec::with_capacity(count_usize);
        let (chunks, _) = raw_sizes.as_chunks::<4>();
        for &chunk in chunks {
            let size = u32::from_le_bytes(chunk);
            if size == 0 {
                return Err(io::Error::other(
                    "empty object entry in multi-object library",
                ));
            }
            let next = cursor
                .checked_add(u64::from(size))
                .ok_or_else(|| io::Error::other("multi-object slice offset overflow"))?;
            if next > end {
                return Err(io::Error::other("truncated multi-object library"));
            }
            slices.push((cursor, size));
            cursor = next;
        }
        if cursor != end {
            return Err(io::Error::other("trailing bytes in multi-object library"));
        }
        Ok(slices)
    }

    fn header_start(&self) -> u64 {
        HEADER_LEN + u64::from(self.recipe)
    }

    fn metadata_start(&self) -> u64 {
        self.header_start() + u64::from(self.header) + u64::from(self.object)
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
    let mut magic = [0; MAGIC_V1.len()];
    let is_library =
        file.read_exact(&mut magic).is_ok() && (&magic == MAGIC_V1 || &magic == MAGIC_V2);
    file.rewind()?;
    let mut text = String::new();
    if !is_library {
        file.read_to_string(&mut text)?;
        return Ok((text, None));
    }
    let directory = Directory::read(&mut file)?;
    file.seek(SeekFrom::Start(HEADER_LEN))?;
    file.take(directory.recipe.into())
        .read_to_string(&mut text)?;
    let mut image = path.to_owned();
    if link && directory.object_slices.is_empty() {
        image.set_extension("rlib");
        let archive = Directory::read(&mut File::open(&image)?)?;
        if archive.object_slices.is_empty() || archive.generation != directory.generation {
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
    slices: Vec<(u64, u32)>,
}

impl Object {
    pub(super) fn copy_all_to(
        &mut self,
        base: &Path,
        next_index: &mut usize,
        out_paths: &mut Vec<PathBuf>,
    ) -> io::Result<()> {
        for &(start, length) in &self.slices {
            let mut name = base.as_os_str().to_owned();
            name.push(format!(".{}.o", *next_index));
            *next_index += 1;
            let path = PathBuf::from(name);
            let mut out = File::create(&path)?;
            self.file.seek(SeekFrom::Start(start))?;
            let size = u64::from(length);
            if io::copy(&mut (&mut self.file).take(size), &mut out)? != size {
                return Err(io::Error::other("truncated library object"));
            }
            out_paths.push(path);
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
        if image.link && directory.object_slices.is_empty() {
            return Err(io::Error::other("missing library object"));
        }
        file.seek(SeekFrom::Start(directory.header_start()))?;
        let mut header = Vec::new();
        (&mut file)
            .take(directory.header.into())
            .read_to_end(&mut header)?;
        let metadata_start = directory.metadata_start();
        let object = if image.link {
            Some(Object {
                file: file.try_clone()?,
                slices: directory.object_slices,
            })
        } else {
            None
        };
        let metadata = MetadataFile::from_offset(file, metadata_start)?;
        Ok(Self {
            header,
            metadata,
            object,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_raw(
        path: &Path,
        magic: &[u8; 17],
        generation: u64,
        recipe: &[u8],
        header: &[u8],
        object_section: &[u8],
        metadata_tail: &[u8],
    ) -> io::Result<()> {
        let mut out = File::create(path)?;
        out.write_all(magic)?;
        out.write_all(&generation.to_le_bytes())?;
        for size in [recipe.len(), header.len(), object_section.len()] {
            let word = u32::try_from(size).map_err(|_| io::Error::other("overflow"))?;
            out.write_all(&word.to_le_bytes())?;
        }
        out.write_all(recipe)?;
        out.write_all(header)?;
        out.write_all(object_section)?;
        out.write_all(metadata_tail)?;
        Ok(())
    }

    #[test]
    fn directory_validates_v1_single_and_v2_multi_object_at_admission() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("rustgm-lib-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;

        // Legacy single-object v1 library.
        let v1_path = dir.join("single.rlib");
        write_raw(&v1_path, MAGIC_V1, 42, b"rec", b"hdr", b"ELF0", b"meta")?;
        let d1 = Directory::read(&mut File::open(&v1_path)?)?;
        assert_eq!(d1.generation, 42);
        assert_eq!(d1.object_slices.len(), 1);
        assert_eq!(d1.object_slices[0].1, 4);

        // Multi-object v2 library with two objects.
        let v2_path = dir.join("multi.rlib");
        let mut section = Vec::new();
        section.extend_from_slice(&2u32.to_le_bytes());
        section.extend_from_slice(&4u32.to_le_bytes());
        section.extend_from_slice(&5u32.to_le_bytes());
        section.extend_from_slice(b"OBJ0");
        section.extend_from_slice(b"OBJ11");
        write_raw(&v2_path, MAGIC_V2, 99, b"rec", b"hdr", &section, b"meta")?;
        let d2 = Directory::read(&mut File::open(&v2_path)?)?;
        assert_eq!(d2.generation, 99);
        assert_eq!(d2.object_slices.len(), 2);
        assert_eq!(d2.object_slices[0].1, 4);
        assert_eq!(d2.object_slices[1].1, 5);
        assert_eq!(d2.object_slices[0].0 + 4, d2.object_slices[1].0);

        // Reject malformed v2 cases at admission: count < 2, empty entry, trailing bytes.
        let bad_count = dir.join("bad_count.rlib");
        let mut s_bad = Vec::new();
        s_bad.extend_from_slice(&1u32.to_le_bytes());
        s_bad.extend_from_slice(&4u32.to_le_bytes());
        s_bad.extend_from_slice(b"OBJ0");
        write_raw(&bad_count, MAGIC_V2, 1, b"", b"", &s_bad, b"meta")?;
        assert!(Directory::read(&mut File::open(&bad_count)?).is_err());

        let bad_empty = dir.join("bad_empty.rlib");
        let mut s_empty = Vec::new();
        s_empty.extend_from_slice(&2u32.to_le_bytes());
        s_empty.extend_from_slice(&0u32.to_le_bytes());
        s_empty.extend_from_slice(&4u32.to_le_bytes());
        s_empty.extend_from_slice(b"OBJ0");
        write_raw(&bad_empty, MAGIC_V2, 1, b"", b"", &s_empty, b"meta")?;
        assert!(Directory::read(&mut File::open(&bad_empty)?).is_err());

        let bad_trailing = dir.join("bad_trailing.rlib");
        section.push(0);
        write_raw(&bad_trailing, MAGIC_V2, 1, b"", b"", &section, b"meta")?;
        assert!(Directory::read(&mut File::open(&bad_trailing)?).is_err());

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
