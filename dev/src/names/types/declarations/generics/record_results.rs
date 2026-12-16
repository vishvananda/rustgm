use super::{Argument, Checker, DefId, HashMap, HashSet, List, Shape, TypeId, regions};
use crate::names::types::aggregates::AppliedField;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ProjectedRecordResult {
    pub(in crate::names::types) nominal: DefId,
    pub(in crate::names::types) field: u32,
    pub(in crate::names::types) input: TypeId,
    pub(in crate::names::types) path: List,
}

impl Checker<'_> {
    pub(in crate::names::types) fn projected_record_result(
        &self,
        owner: DefId,
    ) -> Option<ProjectedRecordResult> {
        self.body_regions
            .record_results
            .as_ref()?
            .get(&owner)
            .copied()
    }

    pub(in crate::names::types) fn forwarded_record_result(&self, owner: DefId) -> bool {
        self.projected_record_result(owner)
            .is_some_and(|result| result.path != List::EMPTY)
    }

    pub(super) fn find_projected_record_result(
        &mut self,
        signature: TypeId,
    ) -> Option<(ProjectedRecordResult, usize)> {
        let crate_data = &self.typed;
        let types = &crate_data.types;
        let Shape::Function {
            binders: 1..,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            return None;
        };
        let Shape::Aggregate(def, nominal, regions, arguments) = types.get(result) else {
            return None;
        };
        if regions == List::EMPTY || arguments == List::EMPTY {
            return None;
        }
        if !crate_data.aggregates.nominals[nominal as usize].projected_fields {
            return self
                .find_forwarded_record_result((def, nominal, regions, arguments), parameters);
        }
        let parameters = types.lists.get(parameters);
        let fields = crate_data.aggregates.application_fields(nominal);
        let projection = |ty| matches!(types.get(ty), Shape::Projection(_, _, regions, _) if regions != List::EMPTY);
        let indexed = (parameters.len().min(fields.len()) > 8).then(|| {
            let mut index = HashMap::default();
            for (position, &input) in parameters
                .iter()
                .enumerate()
                .filter(|&(_, &ty)| projection(ty))
            {
                index
                    .entry(input)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(position));
            }
            index
        });
        let mut matched = None;
        for &field in fields {
            let input = match crate_data.aggregates.applied_field(result, field) {
                AppliedField::Deferred => {
                    let declared = crate_data.aggregates.fields[field as usize].ty;
                    let Some(applied) =
                        self.existing_forwarded_projection(def, declared, regions, arguments)
                    else {
                        continue;
                    };
                    applied
                }
                _ => crate_data.aggregates.field_type(result, field),
            };
            if !projection(input) {
                continue;
            }
            let position = if let Some(index) = &indexed {
                let Some(position) = index.get(&input) else {
                    continue;
                };
                (*position)?
            } else {
                let mut uses = parameters
                    .iter()
                    .enumerate()
                    .filter(|&(_, &ty)| ty == input);
                let Some((position, _)) = uses.next() else {
                    continue;
                };
                if uses.next().is_some() {
                    return None;
                }
                position
            };
            if matched.is_some() {
                return None;
            }
            matched = Some((
                ProjectedRecordResult {
                    nominal: def,
                    field,
                    input,
                    path: List::EMPTY,
                },
                position,
            ));
        }
        matched
    }

    fn existing_forwarded_projection(
        &self,
        owner: DefId,
        declared: TypeId,
        regions: List,
        arguments: List,
    ) -> Option<TypeId> {
        let types = &self.typed.types;
        let Shape::Projection(member, subject, lifetimes, List::EMPTY) = types.get(declared) else {
            return None;
        };
        let before = types.region_lists.get(lifetimes);
        if before.len() != types.region_lists.get(regions).len()
            || !regions::substitute::is_identity(before)
        {
            return None;
        }
        let Shape::Parameter(parameter, _) = types.get(subject) else {
            return None;
        };
        let Argument::Type(actual) =
            self.generics
                .argument(owner, types.arguments.get(arguments), parameter)?
        else {
            return None;
        };
        types.existing_shape(Shape::Projection(
            member,
            actual.concrete()?,
            regions,
            List::EMPTY,
        ))
    }

    fn find_forwarded_record_result(
        &mut self,
        (root, nominal, regions, arguments): (DefId, u32, List, List),
        parameters: List,
    ) -> Option<(ProjectedRecordResult, usize)> {
        let crate_data = &self.typed;
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        let mut parameters = types
            .lists
            .get(parameters)
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, ty)| {
                matches!(types.get(ty), Shape::Projection(_, _, lifetimes, List::EMPTY)
                if lifetimes == regions)
            });
        let (position, input) = parameters.next()?;
        if parameters.next().is_some() {
            return None;
        }
        let mut work = vec![(root, nominal, None)];
        let mut paths = Vec::new();
        let mut visited = HashSet::default();
        let mut found = None;
        while let Some((owner, current, path)) = work.pop() {
            if !visited.insert(current) {
                return None;
            }
            for &field in aggregates.application_fields(current) {
                let ty = aggregates.fields[field as usize].ty;
                if let Some((child, inner)) = aggregates.forwarded_record_field(types, current, ty)
                {
                    let next = paths.len();
                    paths.push((field, path));
                    work.push((child, inner, Some(next)));
                    continue;
                }
                if let Some(path) = path
                    && self.existing_forwarded_projection(owner, ty, regions, arguments)
                        == Some(input)
                    && found.replace((field, path)).is_some()
                {
                    return None;
                }
            }
        }
        let (field, mut position_in_path) = found?;
        let mut fields = Vec::new();
        loop {
            let (field, parent) = paths[position_in_path];
            fields.push(field);
            let Some(parent) = parent else { break };
            position_in_path = parent;
        }
        fields.reverse();
        let path = self
            .body_regions
            .record_field_paths
            .get_or_insert_with(Box::default)
            .intern(&fields);
        Some((
            ProjectedRecordResult {
                nominal: root,
                field,
                input,
                path,
            },
            position,
        ))
    }
}
