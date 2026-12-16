use super::{
    Evaluation, Extent, Image, Place, Result, Shape, Site, TypeId, Value, pop_value, products,
};

enum ByteImage {
    Retained(u32),
    Encoded(Image),
}

impl ByteImage {
    fn bytes<'a>(
        &'a self,
        products: &'a products::Products,
        range: std::ops::Range<usize>,
    ) -> std::result::Result<&'a [u8], &'static str> {
        match self {
            Self::Retained(id) => products.image(*id).initialized_bytes(range),
            Self::Encoded(image) => image.initialized_bytes(range),
        }
    }
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn compare_raw_bytes(
        &mut self,
        source: Site,
        item: TypeId,
        equality: bool,
    ) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let ty = match types.get(types.lists.get(parameters)[0]) {
            Shape::Reference(false, _, ty) | Shape::Pointer(false, ty) => ty,
            _ => unreachable!(),
        };
        let size = if equality {
            self.transfer_layout(ty)?.size
        } else {
            u64::try_from(pop_value(&mut self.values)?.bits())?
        };
        let right = pop_value(&mut self.values)?;
        let left = pop_value(&mut self.values)?;
        if size == 0 {
            return Ok(Value::scalar(u128::from(equality)));
        }
        let a = self.dereference_place(source, left)?;
        let b = self.dereference_place(source, right)?;
        let a_extent = self.pointer_extent(a, ty)?;
        let b_extent = self.pointer_extent(b, ty)?;
        for (place, extent) in [(a, a_extent), (b, b_extent)] {
            self.check_transfer_storage(place, extent, size, source, false)?;
            self.check_transfer_range(extent, size, source)?;
        }
        let left = self.comparison_image(a_extent, a, source)?;
        let right = if a_extent.root.is_some() && a_extent.root == b_extent.root {
            None
        } else {
            Some(self.comparison_image(b_extent, b, source)?)
        };
        let size = usize::try_from(size)?;
        let range = |offset: u64| -> Result<_> {
            let start = usize::try_from(offset)?;
            let end = start
                .checked_add(size)
                .ok_or(crate::source::Missing("constant byte range"))?;
            Ok(start..end)
        };
        let error = |message| self.checker.error(source, message);
        let a = left
            .bytes(&self.products, range(a_extent.offset)?)
            .map_err(error)?;
        let b = right
            .as_ref()
            .unwrap_or(&left)
            .bytes(&self.products, range(b_extent.offset)?)
            .map_err(error)?;
        let value = if equality {
            u32::from(a == b)
        } else {
            u32::from_ne_bytes((a.cmp(b) as i32).to_ne_bytes())
        };
        Ok(Value::scalar(value.into()))
    }

    fn comparison_image(
        &mut self,
        extent: Extent,
        place: Place,
        source: Site,
    ) -> Result<ByteImage> {
        let value = self.image_root_value(extent, place, source)?;
        if let Value::Image(id) = value {
            Ok(ByteImage::Retained(id))
        } else {
            self.image_with_value(extent.size, value, extent.ty, source)
                .map(ByteImage::Encoded)
        }
    }
}
