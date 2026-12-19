use super::{
    HashMap, Reader, Shape, TypeId, TypedCrate, Value, ValueNode, WireResult, Writer, constants,
};
use constants::image::{Image, MAX_BYTES};

pub(super) struct HeapImage {
    pub(super) align: u32,
    bytes: Box<[u8]>,
    initialized: Box<[u64]>,
    edges: Vec<Edge>,
}

struct Edge {
    offset: u32,
    width: u8,
    value: u32,
}

impl HeapImage {
    pub(super) fn from_image(align: u32, image: &Image) -> Self {
        Self {
            align,
            bytes: image.materialize_bytes(0..image.len()),
            initialized: image.initialized_words().into(),
            edges: Vec::new(),
        }
    }

    pub(super) fn record_edges(
        &mut self,
        image: &Image,
        ids: &HashMap<(TypeId, Value), u32>,
    ) -> WireResult<()> {
        for (offset, width, ty, value) in image.relocations() {
            self.edges.push(Edge {
                offset: u32::try_from(offset)
                    .map_err(|_| "metadata heap offset exceeds 32 bits")?,
                width: u8::try_from(width).map_err(|_| "metadata heap relocation is too wide")?,
                value: *ids
                    .get(&(ty, value))
                    .ok_or("missing metadata heap relocation")?,
            });
        }
        Ok(())
    }

    pub(super) fn storage(&self) -> usize {
        size_of::<Self>()
            + self.bytes.len()
            + size_of_val(&*self.initialized)
            + size_of_val(self.edges.as_slice())
    }

    pub(super) fn write(&self, out: &mut Writer) -> WireResult<()> {
        out.word(self.align);
        out.bytes(&self.bytes)?;
        for &word in &self.initialized {
            out.wide(word);
        }
        out.count(self.edges.len())?;
        for edge in &self.edges {
            out.word(edge.offset);
            out.byte(edge.width);
            out.word(edge.value);
        }
        Ok(())
    }

    pub(super) fn read(input: &mut Reader<'_>, nodes: usize) -> WireResult<Self> {
        let align = input.word()?;
        let bytes = input.bytes()?;
        if !align.is_power_of_two() || bytes.len() as u64 > MAX_BYTES {
            return Err("invalid metadata heap allocation layout");
        }
        let words = input.bounded_count(bytes.len().div_ceil(64), 8)?;
        let initialized = (0..words)
            .map(|_| input.wide())
            .collect::<WireResult<Box<_>>>()?;
        let remainder = bytes.len() % 64;
        if remainder != 0
            && initialized
                .last()
                .ok_or("empty allocation initialization mask")?
                >> remainder
                != 0
        {
            return Err("invalid metadata heap initialization mask");
        }
        let count = input.count(9)?;
        let mut edges = Vec::with_capacity(count);
        let mut end = 0;
        for _ in 0..count {
            let offset = input.word()?;
            let width = input.byte()?;
            let value = input.word()?;
            if (offset as usize) < end || !matches!(width, 8 | 16) || (value as usize) >= nodes {
                return Err("invalid metadata heap relocation");
            }
            end = offset as usize + usize::from(width);
            if end > bytes.len() {
                return Err("metadata heap relocation exceeds allocation bounds");
            }
            edges.push(Edge {
                offset,
                width,
                value,
            });
        }
        Ok(Self {
            align,
            bytes: bytes.into(),
            initialized,
            edges,
        })
    }

    pub(super) fn materialize(
        &self,
        typed: &TypedCrate,
        nodes: &[(TypeId, ValueNode)],
        values: &[Value],
    ) -> WireResult<Image> {
        let mut image = Image::restore(&self.bytes, &self.initialized);
        for edge in &self.edges {
            let (ty, node) = nodes[edge.value as usize];
            let value = values[edge.value as usize];
            let width = match typed.types.get(ty) {
                Shape::Pointer(_, target) | Shape::Reference(_, _, target) => {
                    if typed.types.sized(target) { 8 } else { 16 }
                }
                Shape::Function { .. } => 8,
                _ => return Err("invalid metadata heap relocation type"),
            };
            let slice_data = edge.width == 8 && typed.length_pointer_element(ty).is_some();
            if node.is_allocation()
                || width != edge.width && !slice_data
                || !matches!(
                    value,
                    Value::Pointer(_)
                        | Value::Reference(_)
                        | Value::Function(_)
                        | Value::SpecializedFunction(_)
                )
            {
                return Err("invalid metadata heap relocation value");
            }
            image.write_pointer(edge.offset as usize, edge.width as usize, value, ty);
        }
        Ok(image)
    }
}
