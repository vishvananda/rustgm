use std::borrow::Cow;

use super::{
    Checker, DefId, FactResult, FileId, Graph, Missing, Offset, Region, Result, Site, Syntax,
    TypeId, declarations, patterns, store,
};
use crate::literal::number::IntType;
use crate::names::source_bindings::{Role, SourceIntrinsic};
use crate::source::output_index;
use declarations::generics::Argument;
use store::{List, Primitive, Shape};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Position {
    pub(super) line: u32,
    pub(super) column: u32,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct PortableSite {
    pub(super) file: u32,
    pub(super) position: Position,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum CallSite {
    Local(Site),
    Imported(PortableSite),
}

impl CallSite {
    pub(super) fn resolve<'a>(
        self,
        graph: &'a Graph,
        text: &'a patterns::Text,
    ) -> FactResult<(Cow<'a, str>, Position)> {
        Ok(match self {
            Self::Local(site) => {
                let (file, position) = graph.caller_position(site)?;
                (graph.caller_filename(file)?, position)
            }
            Self::Imported(site) => (
                Cow::Borrowed(
                    std::str::from_utf8(text.get(site.file))
                        .map_err(|_| Missing("UTF-8 caller filename"))?,
                ),
                site.position,
            ),
        })
    }
}

pub(in crate::names) struct Lines {
    starts: Vec<u32>,
    continuations: Vec<u32>,
}

impl Lines {
    fn new(source: &str) -> Self {
        let mut index = Self {
            starts: vec![0],
            continuations: Vec::new(),
        };
        for (offset, byte) in (0_u32..).zip(source.bytes()) {
            if byte == b'\n' {
                index.starts.push(offset + 1);
            } else if byte & 0xc0 == 0x80 {
                index.continuations.push(offset);
            }
        }
        index
    }

    fn position(&self, offset: u32) -> FactResult<Position> {
        let line = self.starts.partition_point(|&start| start <= offset);
        let start = self.starts[line - 1];
        let continuation = |at| self.continuations.partition_point(|&byte| byte < at);
        let non_starts = continuation(offset) - continuation(start);
        Ok(Position {
            line: output_index(line)?,
            column: (offset - start - output_index(non_starts)?)
                .checked_add(1)
                .ok_or(Missing("representable caller column"))?,
        })
    }
}

impl Graph {
    pub(super) fn caller_location_intrinsic(&self) -> Option<DefId> {
        let location = self.role(Role::PanicLocation)?;
        let owner = |def| {
            self.metadata
                .as_deref()
                .and_then(|inputs| inputs.locate(def).map(|(krate, _)| krate))
        };
        let provider = owner(location);
        self.source_intrinsics.iter().find_map(|&(def, op)| {
            (op == SourceIntrinsic::CallerLocation && owner(def) == provider).then_some(def)
        })
    }

    pub(super) fn caller_position(&self, site: Site) -> FactResult<(FileId, Position)> {
        let arena = &self.modules.file(site.file).arena;
        let node = arena.node(site.node);
        let offset = match node.kind {
            Syntax::MethodCall(_, name, _) => name.start,
            Syntax::GenericMethodCall(_, method, _) => arena.node(method).span.start,
            _ => node.span.start,
        };
        self.physical_caller_position(site.file, offset)
    }

    pub(super) fn physical_caller_position(
        &self,
        file: FileId,
        offset: Offset,
    ) -> FactResult<(FileId, Position)> {
        let (file, offset) = self
            .expansion
            .as_ref()
            .ok_or(Missing("caller expansion"))?
            .outer_call_site(file, offset);
        let unit = self.modules.file(file);
        let source = unit.expansion.as_ref().ok_or(Missing("caller source"))?;
        let index = source.caller_lines.get_or_init(|| {
            Box::new(Lines::new(
                &unit.source.text()[..source.physical_end as usize],
            ))
        });
        Ok((file, index.position(offset.min(source.physical_end))?))
    }

    pub(super) fn caller_filename(&self, file: FileId) -> FactResult<Cow<'_, str>> {
        Ok(self
            .modules
            .file(file)
            .expansion
            .as_ref()
            .ok_or(Missing("caller filename"))?
            .requested
            .to_string_lossy())
    }
}

pub(super) struct LocationLayout {
    pub(super) location: TypeId,
    pub(super) filename: TypeId,
    pub(super) phantom: u32,
    pub(super) variant: u32,
    pub(super) filename_variant: u32,
    pub(super) fields: [u32; 4],
}

impl Checker<'_> {
    pub(super) fn caller_location_type(&self, reference: TypeId) -> Option<TypeId> {
        let types = &self.typed.types;
        let Shape::Reference(false, Region::Static, location) = types.get(reference) else {
            return None;
        };
        let Shape::Aggregate(def, _, lifetimes, List::EMPTY) = types.get(location) else {
            return None;
        };
        (self.graph.role(Role::PanicLocation) == Some(def)
            && types.region_lists.get(lifetimes) == [Region::Static])
        .then_some(location)
    }

    pub(super) fn complete_caller_location(&mut self) -> Result<()> {
        if self.typed.caller_layout.is_some() {
            return Ok(());
        }
        let Some(def) = self.caller_intrinsic else {
            return Ok(());
        };
        let Some(item) = self.typed.definitions[def.index()] else {
            return Ok(());
        };
        let source = self
            .graph
            .def(def)
            .site
            .unwrap_or_else(|| self.metadata_site());
        let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let location = self
            .caller_location_type(result)
            .ok_or(Missing("caller location type"))?;
        self.prepare_const_value_fields(location)?;
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(location) else {
            unreachable!()
        };
        if let Some(field) = self
            .typed
            .aggregates
            .variants(nominal)
            .first()
            .and_then(|variant| variant.fields.clone().next())
        {
            let filename = self.typed.aggregates.field_type(location, field);
            if matches!(self.typed.types.get(filename), Shape::Aggregate(..)) {
                self.prepare_const_application(filename)?;
            }
        }
        let layout = self.caller_location_fields(location).ok_or_else(|| {
            self.error(
                source,
                "incorrect panic_location storage for caller_location",
            )
        })?;
        self.typed.caller_layout = Some(Box::new(layout));
        Ok(())
    }

    fn caller_location_fields(&self, location: TypeId) -> Option<LocationLayout> {
        let types = &self.typed.types;
        let aggregates = &self.typed.aggregates;
        let Shape::Aggregate(_, nominal, ..) = types.get(location) else {
            return None;
        };
        let header = &aggregates.nominals[nominal as usize];
        let [variant] = aggregates.variants(nominal) else {
            return None;
        };
        if variant.fields.len() != 4 {
            return None;
        }
        let fields = [0_u32, 1, 2, 3].map(|offset| variant.fields.start + offset);
        let [filename, line, column, marker] =
            fields.map(|field| aggregates.field_type(location, field));
        let u32_ty = Primitive::Integer(IntType::U32).ty();
        if header.repr.packed != 0 || line != u32_ty || column != u32_ty {
            return None;
        }
        let Shape::Aggregate(def, phantom, _, args) = types.get(marker) else {
            return None;
        };
        let [Argument::Type(ty)] = types.arguments.get(args) else {
            return None;
        };
        let string = Primitive::Str.ty();
        if self.graph.role(Role::PhantomData) != Some(def)
            || !matches!(types.get(ty.concrete()?), Shape::Reference(false, _, inner) if inner == string)
            || !aggregates.variants(phantom).first()?.fields.is_empty()
        {
            return None;
        }
        let Shape::Aggregate(_, wrapper, List::EMPTY, _) = types.get(filename) else {
            return None;
        };
        let declaration = &aggregates.nominals[wrapper as usize];
        let [storage] = aggregates.variants(wrapper) else {
            return None;
        };
        let pointer = if storage.fields.len() == 1 {
            types.storage_base(aggregates.field_type(filename, storage.fields.start))
        } else {
            return None;
        };
        if !declaration.repr.transparent
            || !aggregates
                .restrictions
                .get(&wrapper)
                .is_some_and(|validity| validity.non_null)
            || !matches!(types.get(pointer), Shape::Pointer(false, inner) if inner == string)
        {
            return None;
        }
        Some(LocationLayout {
            location,
            filename,
            fields,
            variant: header.variants.start,
            filename_variant: declaration.variants.start,
            phantom: aggregates.nominals[phantom as usize].variants.start,
        })
    }
}
