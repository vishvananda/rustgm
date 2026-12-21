use super::{IntType, Layouts, Nominal, OBJECT_LIMIT, Record, TypeId, Types, align_up};

pub(super) fn tag_range<T: Ord + Copy>(
    nominal: &Nominal,
    discriminant: impl Fn(u32) -> u128,
    rank: impl Fn(u128) -> T,
) -> Option<(T, T)> {
    let mut variants = nominal.variants.clone();
    let initial = variants.next()?;
    if nominal.discriminants.discr_start.is_none() && !nominal.discriminants.explicit {
        return Some((
            rank(0),
            rank(u128::from(
                nominal.variants.end - nominal.variants.start - 1,
            )),
        ));
    }
    let first = rank(discriminant(initial));
    Some(variants.fold((first, first), |(min, max), variant| {
        let value = rank(discriminant(variant));
        (min.min(value), max.max(value))
    }))
}

pub(super) fn smallest_tag(first: i128, last: i128) -> IntType {
    if first < 0 {
        if first >= i8::MIN.into() && last <= i8::MAX.into() {
            IntType::I8
        } else if first >= i16::MIN.into() && last <= i16::MAX.into() {
            IntType::I16
        } else if first >= i32::MIN.into() && last <= i32::MAX.into() {
            IntType::I32
        } else {
            IntType::I64
        }
    } else if last <= u8::MAX.into() {
        IntType::U8
    } else if last <= u16::MAX.into() {
        IntType::U16
    } else if last <= u32::MAX.into() {
        IntType::U32
    } else {
        IntType::U64
    }
}

pub(super) enum Offsets<'a> {
    Trial(&'a mut [u64]),
    Declared(usize),
    Applied(usize),
    Tuple(usize),
}

impl Offsets<'_> {
    fn get<'a>(&'a mut self, layouts: &'a mut Layouts, count: usize) -> &'a mut [u64] {
        let (table, start) = match *self {
            Self::Trial(ref mut trial) => return &mut trial[..count],
            Self::Declared(start) => (&mut layouts.field_offsets, start),
            Self::Applied(start) => (&mut layouts.applied_field_offsets, start),
            Self::Tuple(start) => (&mut layouts.tuple_offsets, start),
        };
        &mut table[start..start + count]
    }
}

impl Layouts {
    pub(super) fn compact_record(
        &mut self,
        types: &Types,
        fields: impl ExactSizeIterator<Item = TypeId>,
        offsets: Offsets<'_>,
        prefix: u32,
    ) -> std::result::Result<Record, &'static str> {
        self.pack_fields(types, fields, offsets, Record::new(prefix))
    }

    pub(super) fn pack_fields(
        &mut self,
        types: &Types,
        fields: impl ExactSizeIterator<Item = TypeId>,
        mut offsets: Offsets<'_>,
        mut record: Record,
    ) -> std::result::Result<Record, &'static str> {
        const OVERFLOW: &str = "layout exceeds the target object-size limit";
        let count = fields.len();
        let mut inline = [0u8; 16];
        let mut wide = if count > inline.len() {
            std::mem::take(&mut self.compact_alignments)
        } else {
            Vec::new()
        };
        let groups = if let Some(groups) = inline.get_mut(..count) {
            groups
        } else {
            wide.resize(count, 0);
            wide.as_mut_slice()
        };
        // Sized fields have power-of-two alignments and a size divisible by
        // their alignment. Packing alignment groups largest first therefore
        // needs no inter-group padding. Declaration order breaks ties, and
        // the offset table stays indexed by the original field identity.
        let mut sizes = [0u64; u32::BITS as usize];
        let prefix = u32::try_from(record.size).map_err(|_| OVERFLOW)?;
        let mut used = 0u32;
        for (index, field) in fields.enumerate() {
            let item = self
                .field_layout(types, field)
                .ok_or("aggregate field layout is outside the supported profile")?;
            let class = item.align_log2 as usize;
            debug_assert_eq!(item.size % u64::from(item.align()), 0);
            groups[index] = item.align_log2;
            used |= 1 << class;
            offsets.get(self, count)[index] = sizes[class];
            sizes[class] = sizes[class].checked_add(item.size).ok_or(OVERFLOW)?;
            record.align = record.align.max(item.align());
            record.include(item);
        }
        record.size = pack_groups(&mut sizes, used, prefix, record.align).ok_or(OVERFLOW)?;
        if prefix != 0 || !used.is_power_of_two() {
            for (offset, &group) in offsets.get(self, count).iter_mut().zip(groups.iter()) {
                *offset += sizes[group as usize];
            }
        }
        if count > inline.len() && wide.capacity() <= 4096 {
            wide.clear();
            self.compact_alignments = wide;
        }
        Ok(record)
    }
}

fn pack_groups(sizes: &mut [u64; 32], used: u32, prefix: u32, alignment: u32) -> Option<u64> {
    if prefix != 0 && !used.is_power_of_two() {
        // A tag can share the initial word with a low-alignment group,
        // even if that group extends beyond the first alignment gap.
        // Compare both directions over the alignment buckets, then
        // commit only the selected offsets.
        let mut increasing = [0u64; 32];
        let ascending = place_groups(sizes, &mut increasing, used, prefix, true);
        let mut decreasing = [0u64; 32];
        let descending = place_groups(sizes, &mut decreasing, used, prefix, false);
        match (
            ascending.and_then(|size| align_up(size, alignment)),
            descending.and_then(|size| align_up(size, alignment)),
        ) {
            (Some(a), b) if b.is_none_or(|b| a <= b) => {
                *sizes = increasing;
                return ascending;
            }
            (_, Some(_)) => {
                *sizes = decreasing;
                return descending;
            }
            _ => return None,
        }
    }
    // Untagged groups need no inter-group padding. A single group with
    // a tag only needs its initial alignment.
    let mut size = align_up(prefix.into(), alignment)?;
    let mut append = used;
    while append != 0 {
        let class = u32::BITS - 1 - append.leading_zeros();
        append &= !(1 << class);
        let bytes = std::mem::replace(&mut sizes[class as usize], size);
        size = size
            .checked_add(bytes)
            .filter(|&size| size <= OBJECT_LIMIT)?;
    }
    Some(size)
}

fn place_groups(
    sizes: &[u64; 32],
    offsets: &mut [u64; 32],
    mut groups: u32,
    prefix: u32,
    increasing: bool,
) -> Option<u64> {
    let mut size = u64::from(prefix);
    while groups != 0 {
        let class = if increasing {
            groups.trailing_zeros()
        } else {
            u32::BITS - 1 - groups.leading_zeros()
        };
        let flag = 1 << class;
        groups &= !flag;
        let start = align_up(size, flag)?;
        offsets[class as usize] = start;
        size = start
            .checked_add(sizes[class as usize])
            .filter(|&size| size <= OBJECT_LIMIT)?;
    }
    Some(size)
}
