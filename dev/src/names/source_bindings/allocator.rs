use super::{Error, ExpansionError, Graph, NameAttribute, ROOT};
use crate::names::metadata::{Reader, WireResult, Writer};

/// Allocator declarations are crate-local. The requirement is resolved only
/// when the last crate of the program is known, after alloc and before link.
#[derive(Default)]
pub(crate) struct AllocatorSelection {
    required: bool,
    provider: Option<Provider>,
}

enum Provider {
    Library,
    Global,
}

impl AllocatorSelection {
    pub(crate) fn include(&mut self, graph: &Graph, program: bool) -> Result<Self, ExpansionError> {
        let mut local = Self::default();
        let file = graph.modules.get(ROOT).file;
        for attribute in graph.root_attributes() {
            let NameAttribute::AllocatorRequirement {
                offset,
                default_provider,
            } = attribute
            else {
                continue;
            };
            if !graph.requests_feature("allocator_internals") {
                let name = if default_provider {
                    "default_lib_allocator"
                } else {
                    "needs_allocator"
                };
                return Err(Error::new(
                    file,
                    offset,
                    format!("`#![{name}]` requires `#![feature(allocator_internals)]`"),
                )
                .into());
            }
            if default_provider {
                local.provider = Some(Provider::Library);
            } else {
                local.required = true;
            }
        }
        if graph
            .expansion
            .as_ref()
            .is_some_and(|expanded| expanded.global_allocator)
        {
            local.provider = Some(Provider::Global);
        }
        self.extend(&local)
            .map_err(|message| Error::new(file, 0, message))?;
        if program && self.required && self.provider.is_none() {
            return Err(Error::new(
                file,
                0,
                concat!(
                    "no global memory allocator found but one is required; link to std or add ",
                    "`#[global_allocator]` to a static item that implements the GlobalAlloc trait"
                ),
            )
            .into());
        }
        Ok(local)
    }

    pub(crate) fn extend(&mut self, local: &Self) -> Result<(), &'static str> {
        self.required |= local.required;
        match (&self.provider, &local.provider) {
            (Some(Provider::Global), Some(Provider::Global)) => {
                return Err("allocator attribute requires a unique provider");
            }
            (_, Some(Provider::Global)) => self.provider = Some(Provider::Global),
            (None, Some(Provider::Library)) => self.provider = Some(Provider::Library),
            _ => {}
        }
        Ok(())
    }

    pub(in crate::names) fn write(&self, out: &mut Writer) {
        out.byte(u8::from(self.required));
        out.byte(match self.provider {
            None => 0,
            Some(Provider::Library) => 1,
            Some(Provider::Global) => 2,
        });
    }

    pub(in crate::names) fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        let required = input.boolean()?;
        let provider = match input.byte()? {
            0 => None,
            1 => Some(Provider::Library),
            2 => Some(Provider::Global),
            _ => return Err("invalid hosted allocator"),
        };
        Ok(Self { required, provider })
    }
}
