use super::super::selected::BOOL;
use super::{
    AggregateOp, BlockId, Builder, NodeId, Place, ProjectionKind, Rvalue, Shape, Terminator, TypeId,
};

impl Builder<'_> {
    pub(super) fn return_derived_equality(
        &mut self,
        source: NodeId,
        inputs: [(Place, TypeId); 2],
        items: &[TypeId],
    ) {
        let Shape::Reference(_, _, owner) = self.typed.types.get(inputs[0].1) else {
            unreachable!()
        };
        let aggregates = &self.typed.aggregates;
        let (variants, is_enum, packed) = match self.typed.types.get(owner) {
            Shape::Aggregate(_, nominal, ..) => {
                let nominal = &aggregates.nominals[nominal as usize];
                (
                    nominal.variants.clone(),
                    nominal.is_enum,
                    nominal.repr.packed != 0,
                )
            }
            Shape::Tuple(_) => (0..0, false, false),
            _ => unreachable!(),
        };
        if is_enum && variants.is_empty() || !is_enum && items.is_empty() {
            for (place, reference) in inputs {
                self.read(source, reference, place);
            }
            let value = self.eval(source, BOOL, Rvalue::Immediate(1));
            self.return_value(source, value);
            return;
        }
        let places = inputs.map(|(place, reference)| self.project(source, place, reference));
        let first = self.model.blocks.len() - self.body.blocks.first();
        for _ in items {
            self.block(source);
        }
        let failure = self.block(source);
        let continuations = (first..failure.index()).map(BlockId::new);
        let mut calls = items.iter().copied().zip(continuations);
        if is_enum {
            for variant in variants.clone() {
                let matching = self.block(source);
                let next = if variant + 1 == variants.end {
                    failure
                } else {
                    self.block(source)
                };
                let tag = self.eval(source, BOOL, Rvalue::VariantTest(places[0], variant));
                self.terminate(source, Terminator::Branch(tag, matching, next));
                self.enter(matching);
                let compare = self.block(source);
                let tag = self.eval(source, BOOL, Rvalue::VariantTest(places[1], variant));
                self.terminate(source, Terminator::Branch(tag, compare, failure));
                self.enter(compare);
                self.compare_equality_fields(
                    source,
                    (owner, Some(variant), packed),
                    places,
                    &mut calls,
                    failure,
                );
                if next != failure {
                    self.enter(next);
                }
            }
        } else {
            let variant = (!variants.is_empty()).then_some(variants.start);
            self.compare_equality_fields(
                source,
                (owner, variant, packed),
                places,
                &mut calls,
                failure,
            );
        }
        self.enter(failure);
        let value = self.eval(source, BOOL, Rvalue::Immediate(0));
        self.return_value(source, value);
    }

    fn compare_equality_fields(
        &mut self,
        source: NodeId,
        (owner, variant, packed): (TypeId, Option<u32>, bool),
        places: [Place; 2],
        calls: &mut impl Iterator<Item = (TypeId, BlockId)>,
        failure: BlockId,
    ) {
        let (fields, tuple) = if let Some(variant) = variant {
            (
                self.typed.aggregates.variants[variant as usize]
                    .fields
                    .clone(),
                None,
            )
        } else {
            let Shape::Tuple(fields) = self.typed.types.get(owner) else {
                unreachable!()
            };
            let fields = self.typed.types.lists.get(fields);
            (0..fields.len() as u32, Some(fields))
        };
        for field in fields {
            let (selection, ty) = if let Some(tuple) = tuple {
                (AggregateOp::TupleField(field), tuple[field as usize])
            } else {
                (
                    AggregateOp::Field(field),
                    self.typed.aggregates.field_type(owner, field),
                )
            };
            let short_drops = self.scratch.short_drops.len();
            let inputs = places.map(|base| {
                let place = self.new_projection(
                    source,
                    base,
                    ty,
                    ProjectionKind::Field { owner, selection },
                );
                if packed {
                    let value = self.read(source, ty, place);
                    Place::Local(self.temporary_local(source, value))
                } else {
                    place
                }
            });
            let (item, next) = calls.next().unwrap();
            let equal = self.compare_owned_places(source, item, inputs);
            self.end_short_drops(source, short_drops);
            self.terminate(source, Terminator::Branch(equal, next, failure));
            self.enter(next);
        }
        let value = self.eval(source, BOOL, Rvalue::Immediate(1));
        self.return_value(source, value);
    }
}
