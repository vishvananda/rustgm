//! Physical frame access consumes only an already proved generated future body.
use super::{Address, Lower, Projected, Representation, Selected};
use crate::{
    body::ir::{LocalId, Place, ProjectionId},
    lowir::vocabulary::Type,
};

impl Lower<'_, '_, '_> {
    pub(super) fn anchor_future_locals(&mut self, frame: ProjectionId) -> Result<(), &'static str> {
        if self.future_pins.is_empty() || frame != ProjectionId(1) {
            return Ok(());
        }
        let base = self
            .place(Place::Projection(frame))?
            .ok_or("pinned future has no actual anchored frame address")?;
        for pinned in self.future_pins {
            let offset = self.future_offset(pinned.field)?;
            let address = self.offset(base, offset)?;
            let local = self
                .locals
                .get_mut(pinned.local.0 as usize)
                .ok_or("pinned future lost its actual authored local")?;
            if local.replace(address).is_some() {
                return Err("pinned future local has already been anchored");
            }
        }
        Ok(())
    }

    pub(super) fn project_future(
        &mut self,
        id: ProjectionId,
        base: Option<Address>,
    ) -> Result<(), &'static str> {
        let offset = self.future_offset(id)?;
        let projection = &self.body.projections[id.0 as usize];
        let retained = self.context.layout(projection.ty)?.size != 0
            || self.addresses.needs(Place::Projection(id));
        let address = if retained {
            Some(self.offset(
                base.ok_or("future field has no actual frame storage")?,
                offset,
            )?)
        } else {
            None
        };
        self.projections[id.0 as usize] = Projected::Ready(address);
        Ok(())
    }

    pub(super) fn future_offset(&mut self, id: ProjectionId) -> Result<u64, &'static str> {
        let projection = self
            .body
            .projections
            .get(id.0 as usize)
            .ok_or("future native field lost its actual projection")?;
        let index = crate::body::coroutines::field(self.context.types, self.body, projection)?;
        let layout = self.context.layout(self.place_type(projection.base)?)?;
        let [variant] = self.context.layouts.variants(&layout) else {
            return Err("future native field lost its actual single storage layout");
        };
        let fields = self
            .context
            .types
            .list(variant.fields)
            .ok_or("future native field lost its actual layout fields")?;
        if fields.get(index as usize).copied() != Some(projection.ty) {
            return Err("future native field differs from its actual typed layout");
        }
        self.context
            .layouts
            .offsets(variant)
            .get(index as usize)
            .copied()
            .ok_or("future native field lost its actual byte offset")
    }

    pub(super) fn future_take(
        &mut self,
        id: ProjectionId,
        target: LocalId,
    ) -> Result<(), &'static str> {
        let projection =
            crate::body::coroutines::transfer(self.context.types, self.body, id, target)?;
        if let Ok(index) = self
            .future_pins
            .binary_search_by_key(&target.0, |pin| pin.local.0)
            && self.future_pins[index].field == id
        {
            // This closed entry resumes the logical local in its existing
            // pinned backing. Copying bytes would break its address identity.
            return self
                .place(Place::Local(target))?
                .ok_or("pinned local restore lacks its physical backing")
                .map(|_| ());
        }
        let representation = self.context.representation(projection.ty)?;
        let input = match representation {
            Representation::Scalar(Type::Void) => Selected::Unit,
            Representation::Scalar(ty) => {
                let source = self
                    .place(Place::Projection(id))?
                    .ok_or("future scalar transfer lost its actual source storage")?;
                Selected::Runtime(self.builder.load(ty, source.operand)?)
            }
            Representation::Object(_) | Representation::ScalarObject(_) => Selected::Object(
                self.place(Place::Projection(id))?
                    .ok_or("future object transfer lost its actual source storage")?,
            ),
        };
        let destination = self.place(Place::Local(target))?;
        self.write(destination, input, projection.ty)
    }

    pub(super) fn future_anchor(
        &self,
        id: ProjectionId,
        local: LocalId,
    ) -> Result<(), &'static str> {
        crate::body::coroutines::transfer(self.context.types, self.body, id, local)?;
        let index = self
            .future_pins
            .binary_search_by_key(&local.0, |pin| pin.local.0)
            .map_err(|_| "future anchor has no actual pinned storage")?;
        if self.future_pins[index].field != id {
            return Err("future anchor changed its actual permanent frame field");
        }
        Ok(())
    }

    pub(super) fn future_save(
        &mut self,
        id: ProjectionId,
        source: LocalId,
    ) -> Result<(), &'static str> {
        let projection =
            crate::body::coroutines::transfer(self.context.types, self.body, id, source)?;
        if self.context.layout(projection.ty)?.size == 0 {
            return Ok(());
        }
        let address = self
            .place(Place::Local(source))?
            .ok_or("future partial save lost its actual source backing")?;
        let destination = self.place(Place::Projection(id))?;
        let value = match self.context.representation(projection.ty)? {
            Representation::Scalar(ty) => {
                Selected::Runtime(self.builder.load(ty, address.operand)?)
            }
            // Copy the representation through disjoint saved storage. No typed
            // read or use is performed for any moved-out fields or padding.
            Representation::Object(_) | Representation::ScalarObject(_) => {
                Selected::Object(address)
            }
        };
        self.write(destination, value, projection.ty)
    }
}
