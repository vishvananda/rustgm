//! The extra facts a source graph used to carry in memory between units.
//! The indexed PA32 image itself stays unchanged. In particular a consumer
//! can open the directory without fetching any of the checked templates.
use super::{
    LibraryIdentity, MetadataOutput, MetadataSource, Reader, SourceArtifacts, SourcePrivacy,
    WireResult, Writer, read_file,
};
use crate::names::{AllocatorSelection, NativeLinks};

impl MetadataOutput {
    pub(crate) fn hosted_fingerprint(&self) -> u64 {
        use std::hash::BuildHasher;
        crate::fasthash::Build.hash_one((&self.tail.0, &self.sections, &self.payloads))
    }

    pub(crate) fn hosted_header(
        &self,
        allocation: &AllocatorSelection,
        links: &NativeLinks,
    ) -> WireResult<Vec<u8>> {
        let mut out = Writer::default();
        allocation.write(&mut out);
        links.write_hosted(&mut out)?;
        out.count(self.privacy.types.len())?;
        for &owner in &self.privacy.types {
            out.count(owner)?;
        }
        for items in [&self.privacy.constants, &self.privacy.values] {
            out.count(items.len())?;
            for (owner, name) in items {
                out.count(*owner)?;
                out.string(name)?;
            }
        }
        Ok(out.0)
    }
}

impl SourcePrivacy {
    fn read(input: &mut Reader<'_>, definitions: usize) -> WireResult<Self> {
        let owner = |input: &mut Reader<'_>| {
            let index = input.word()? as usize;
            (index < definitions)
                .then_some(index)
                .ok_or("invalid private declaration owner")
        };
        let types = (0..input.count(4)?)
            .map(|_| owner(input))
            .collect::<WireResult<_>>()?;
        let mut items = || {
            (0..input.count(8)?)
                .map(|_| Ok((owner(input)?, input.string()?.into())))
                .collect::<WireResult<_>>()
        };
        Ok(Self {
            types,
            constants: items()?,
            values: items()?,
        })
    }
}

impl SourceArtifacts {
    /// Open one already compiled provider. Identity is checked before
    /// installing its bindings, even if this client only names another crate.
    pub(crate) fn import(
        &mut self,
        key: &str,
        name: &str,
        expected: &LibraryIdentity,
        header: &[u8],
        file: Box<dyn MetadataSource>,
    ) -> Result<(AllocatorSelection, NativeLinks), String> {
        let artifact = read_file(file, false)?;
        if &artifact.identity != expected.crate_identity() {
            return Err(format!(
                "wrong library for {key}: got {}",
                artifact.identity
            ));
        }
        if self.artifacts.contains_key(&artifact.identity) {
            return Err(format!("duplicate hosted library {}", artifact.identity));
        }
        let mut input = Reader::new(header);
        let allocation = AllocatorSelection::read(&mut input)?;
        let links = NativeLinks::read_hosted(&mut input)?;
        let privacy = SourcePrivacy::read(&mut input, artifact.definitions.len())?;
        input.finish()?;
        self.install(key, name, artifact, privacy)?;
        Ok((allocation, links))
    }
}
