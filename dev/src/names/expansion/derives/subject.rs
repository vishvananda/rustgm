//! The fields and projection bounds are common to every derive on an item.
use super::{Item, ItemKind, Missing, Names, NodeId, Span, Syntax, load, projection_bounds};
use crate::syntax::Children;
use crate::syntax::items::Shape;
use std::ops::Range;

pub(super) struct Subject {
    pub(super) name: Span,
    pub(super) cases: Vec<Case>,
    pub(super) fields: Vec<Field>,
    pub(super) projections: Vec<Span>,
    pub(super) enum_: bool,
    pub(super) packed: bool,
}

pub(super) struct Case {
    pub(super) name: Span,
    pub(super) variant: Option<NodeId>,
    pub(super) shape: Shape,
    fields: Range<usize>,
}

pub(super) struct Field {
    pub(super) name: Option<Span>,
    pub(super) ty: NodeId,
}

impl Subject {
    pub(super) fn cached<'a>(
        cache: &'a mut Option<Self>,
        file: &load::File,
        item: &Item,
        packed: bool,
        names: &mut Names,
    ) -> Result<&'a Self, Missing> {
        if let Some(subject) = cache {
            return Ok(subject);
        }
        let name = item.name.ok_or(Missing("derive subject name"))?;
        let mut subject = Self {
            name,
            cases: Vec::new(),
            fields: Vec::new(),
            projections: Vec::new(),
            enum_: false,
            packed,
        };
        match item.kind {
            ItemKind::Struct(shape, fields) => {
                subject.case(file, name, None, shape, fields)?;
            }
            ItemKind::Union(fields) => {
                subject.case(file, name, None, Shape::Record, fields)?;
            }
            ItemKind::Enum(variants) => {
                subject.enum_ = true;
                for node in file
                    .arena
                    .children(variants)
                    .filter_map(|node| file.unwrap(node))
                {
                    let Syntax::Variant(id) = file.arena.node(node).kind else {
                        return Err(Missing("derive variant"));
                    };
                    let variant = &file.arena.items.variants[id as usize];
                    subject.case(
                        file,
                        variant.name,
                        Some(node),
                        variant.shape,
                        variant.fields,
                    )?;
                }
            }
            _ => return Err(Missing("derive subject")),
        }
        subject.projections = projection_bounds::collect(
            file,
            item,
            names,
            subject.fields.iter().map(|field| field.ty),
        );
        Ok(cache.insert(subject))
    }

    fn case(
        &mut self,
        file: &load::File,
        name: Span,
        variant: Option<NodeId>,
        shape: Shape,
        fields: Children,
    ) -> Result<(), Missing> {
        let start = self.fields.len();
        for node in file
            .arena
            .children(fields)
            .filter_map(|node| file.unwrap(node))
        {
            let (name, _, ty) = file
                .arena
                .node(node)
                .kind
                .field()
                .ok_or(Missing("derive field"))?;
            self.fields.push(Field { name, ty });
        }
        self.cases.push(Case {
            name,
            variant,
            shape,
            fields: start..self.fields.len(),
        });
        Ok(())
    }

    pub(super) fn fields(&self, case: &Case) -> &[Field] {
        &self.fields[case.fields.clone()]
    }
}
