use super::{Error, ExpansionError, Graph, NameAttribute, ROOT};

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
    pub(crate) fn include(&mut self, graph: &Graph, program: bool) -> Result<(), ExpansionError> {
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
                self.provider.get_or_insert(Provider::Library);
            } else {
                self.required = true;
            }
        }
        if graph
            .expansion
            .as_ref()
            .is_some_and(|expanded| expanded.global_allocator)
        {
            if matches!(self.provider, Some(Provider::Global)) {
                return Err(
                    Error::new(file, 0, "allocator attribute requires a unique provider").into(),
                );
            }
            self.provider = Some(Provider::Global);
        }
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
        Ok(())
    }
}
