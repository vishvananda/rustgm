use super::{
    Constant, ConstantPlace, DereferenceUse, Evaluation, Execution, LocalId, Place, Projection,
    ProjectionId, ProjectionKind, PromotedTemporary, Result, SliceProjection, array_length, scalar,
};

impl Execution<'_> {
    fn guard_address(&self, local: LocalId) -> Option<ConstantPlace> {
        self.guard_aliases.as_ref()?.get(&local).copied()
    }

    pub(super) fn read(&mut self, eval: &mut Evaluation<'_, '_>, place: Place) -> Result<Constant> {
        let value = match place {
            Place::Local(local) if let Some(address) = self.guard_address(local) => {
                return eval.metadata_load_place(self.site, address);
            }
            Place::Local(local) => eval.metadata_slot(self.local(local))?,
            Place::Temporary(value) => self.operand(eval, value)?,
            Place::Static(def) => eval.metadata_static(self.site, def)?,
            Place::Projection(_) => {
                let address = self.address(eval, place)?;
                return eval.metadata_load_place(self.site, address);
            }
        };
        if matches!(value, Constant::Unfilled) {
            return Err(eval.metadata_error(
                self.site,
                "metadata constant requires an initialized operand",
            ));
        }
        if let Constant::Image(id) = value {
            let ty = match place {
                Place::Local(local) => self.model.locals[local.index()].ty,
                Place::Temporary(temp) => self.model.values[temp.index()].ty,
                Place::Static(def) => eval.metadata_static_type(self.site, def)?,
                Place::Projection(_) => unreachable!(),
            };
            return eval.metadata_image(self.site, ty, id);
        }
        Ok(eval.metadata_share(value))
    }

    pub(super) fn project_statement(
        &mut self,
        eval: &mut Evaluation<'_, '_>,
        id: ProjectionId,
    ) -> Result<()> {
        let projection = &self.model.projections[id.index()];
        if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
            let base = self.address(eval, projection.base)?;
            let address = self.project(eval, projection, base)?;
            self.dereferences
                .get_or_insert_with(Box::default)
                .insert(id, address);
        } else if matches!(projection.kind, ProjectionKind::Index { .. }) {
            self.address(eval, Place::Projection(id))?;
        }
        Ok(())
    }

    pub(super) fn address(
        &mut self,
        eval: &mut Evaluation<'_, '_>,
        mut place: Place,
    ) -> Result<ConstantPlace> {
        // Metadata projections can only refer to an earlier projection.
        // Walk that path iteratively and reuse the buffer across executions.
        let mut address = loop {
            match place {
                Place::Local(local) => {
                    if let Some(address) = self.guard_address(local) {
                        break address;
                    }
                    let ty = eval.metadata_type(self.site, self.model.locals[local.index()].ty)?;
                    break eval.metadata_local_place(self.local(local), ty)?;
                }
                Place::Temporary(value) => {
                    if let Some(&PromotedTemporary::Imported(id)) =
                        self.model.promoted_temporaries.get(&value.index())
                    {
                        break eval.metadata_promoted_place(self.site, id, self.steps)?;
                    }
                    let ty = eval.metadata_type(self.site, self.model.values[value.index()].ty)?;
                    break eval.metadata_local_place(self.temporary(value), ty)?;
                }
                Place::Static(def) => break eval.metadata_static_place(self.site, def)?,
                Place::Projection(id) => {
                    if let Some(&address) = self
                        .dereferences
                        .as_ref()
                        .and_then(|addresses| addresses.get(&id))
                    {
                        break address;
                    }
                    self.projection_path.push(id);
                    place = self.model.projections[id.index()].base;
                }
            }
        };
        while let Some(id) = self.projection_path.pop() {
            address = self.project(eval, &self.model.projections[id.index()], address)?;
        }
        Ok(address)
    }

    fn project(
        &self,
        eval: &mut Evaluation<'_, '_>,
        projection: &Projection,
        base: ConstantPlace,
    ) -> Result<ConstantPlace> {
        let site = self.site;
        match projection.kind {
            ProjectionKind::Dereference { raw, usage, .. } => {
                let pointer = eval.metadata_load_place(site, base)?;
                let view = if raw {
                    Some((
                        eval.metadata_type(site, projection.ty)?,
                        usage != DereferenceUse::CastAddress,
                    ))
                } else {
                    None
                };
                eval.metadata_dereference_place(site, pointer, view)
            }
            ProjectionKind::OwnedDeref { .. } => {
                Err(eval.metadata_error(site, "constant execution cannot dereference an owned box"))
            }
            ProjectionKind::Field { owner, selection } => {
                let owner = eval.metadata_type(site, owner)?;
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_field_place(site, base, ty, owner, selection)
            }
            ProjectionKind::Index { index, .. } => {
                let index = u64::try_from(scalar(eval, site, self.operand(eval, index)?)?)?;
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_index_place(site, base, index, ty)
            }
            ProjectionKind::Elements { first, .. } => {
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_index_place(site, base, array_length(first), ty)
            }
            ProjectionKind::Subarray { first, .. } => {
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_subarray_place(site, base, array_length(first), ty)
            }
            ProjectionKind::Slice(SliceProjection::Index(index)) => {
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_index_place(site, base, u64::from(index), ty)
            }
            ProjectionKind::Slice(SliceProjection::FromEnd(offset, _)) => {
                let length = eval.metadata_length(site, base)?;
                let index = length
                    .checked_sub(u64::from(offset))
                    .ok_or_else(|| eval.metadata_error(site, "constant index is out of bounds"))?;
                let ty = eval.metadata_type(site, projection.ty)?;
                eval.metadata_index_place(site, base, index, ty)
            }
            ProjectionKind::Slice(SliceProjection::Subslice(first, trailing)) => {
                eval.metadata_subslice_place(site, base, u64::from(first), u64::from(trailing))
            }
            ProjectionKind::Slice(SliceProjection::Range(start, end)) => {
                let start = u64::try_from(scalar(eval, site, self.operand(eval, start)?)?)?;
                let end = u64::try_from(scalar(eval, site, self.operand(eval, end)?)?)?;
                let length = eval.metadata_length(site, base)?;
                let tail = length
                    .checked_sub(end)
                    .filter(|_| start <= end)
                    .ok_or_else(|| eval.metadata_error(site, "constant index is out of bounds"))?;
                eval.metadata_subslice_place(site, base, start, tail)
            }
        }
    }
}
