//! Move row headers out of the body stream in-place after contract accounting.
//! The directory stores lengths in capture order and a permutation in owner
//! order. Each range is accounted for exactly once, even for empty closures.
use super::{
    BodyFlavor, BodyOwner, BodyRow, INLINE_PROMOTION, INLINE_ROOT, InlineRow, Kind, MetadataOutput,
    Range, Reader, WireResult, Writer, item_kind, proofs,
};

fn strip<const N: usize>(bytes: &mut Vec<u8>, mut entry: impl FnMut([u8; N], usize)) {
    let mut start = 0;
    let mut dest = 0;
    while start < bytes.len() {
        let length = u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap()) as usize;
        start += 4;
        let end = start + length;
        entry(bytes[start..start + N].try_into().unwrap(), length - N);
        bytes.copy_within(start + N..end, dest);
        dest += length - N;
        start = end;
    }
    bytes.truncate(dest);
}

impl MetadataOutput {
    pub(in crate::names) fn templates(
        &mut self,
        count: usize,
        mut bodies: Writer,
        inline_count: usize,
        mut inline: Writer,
        proofs: Option<proofs::Proofs>,
    ) {
        self.tail.count(count);
        if self.payloads.is_none() {
            self.append_section(bodies);
            self.tail.count(inline_count);
            self.append_section(inline);
            return;
        }
        let mut slots = Vec::with_capacity(count);
        strip::<5>(&mut bodies.0, |header, length| {
            let owner = u32::from_le_bytes(header[..4].try_into().unwrap());
            slots.push((owner, header[4], slots.len()));
            self.tail.compact_count(length);
        });
        slots.sort_unstable_by_key(|slot| slot.0);
        let mut previous = 0;
        for (owner, flags, slot) in slots {
            self.tail.compact_word(owner - previous);
            self.tail.byte(flags);
            self.tail.compact_count(slot);
            previous = owner;
        }
        self.tail.count(inline_count);
        strip::<8>(&mut inline.0, |header, length| {
            self.tail.0.extend(header);
            self.tail.compact_count(length);
        });
        proofs.unwrap().publish(&mut self.tail, &mut inline.0);
        self.payloads = Some((bodies.0, inline.0));
    }
}

impl BodyRow {
    pub(super) fn new(
        owner: u32,
        flags: u8,
        bytes: Range<u32>,
        generated: bool,
    ) -> WireResult<Self> {
        if !(matches!(flags, 1..=8) || generated && matches!(flags, 17 | 33))
            || flags == 4 && !bytes.is_empty()
        {
            return Err("invalid metadata body flavor");
        }
        let flavor = BodyFlavor {
            generic: flags & 1 != 0,
            const_: flags & 2 != 0,
            owner: match flags {
                33 => BodyOwner::GeneratedBlock,
                17 => BodyOwner::AsyncFunction,
                8 => BodyOwner::Initializer,
                4..=7 => BodyOwner::Closure,
                _ => BodyOwner::Function,
            },
        };
        Ok(Self {
            owner,
            flavor,
            bytes,
        })
    }
}

pub(super) fn payload_range(input: &mut Reader<'_>, next: &mut u32) -> WireResult<Range<u32>> {
    let start = *next;
    *next = start
        .checked_add(input.compact_word()?)
        .ok_or("oversized metadata payload")?;
    Ok(start..*next)
}

pub(super) fn read_bodies(
    input: &mut Reader<'_>,
    definitions: usize,
    next: &mut u32,
) -> WireResult<Vec<BodyRow>> {
    let count = input.count(4)?;
    if count >= definitions && count != 0 {
        return Err("metadata body owner index out of bounds");
    }
    let mut ranges = Vec::with_capacity(count);
    for _ in 0..count {
        ranges.push(payload_range(input, next)?);
    }
    let mut bodies = Vec::with_capacity(count);
    let mut owner = 0u32;
    for _ in 0..count {
        let delta = input.compact_word()?;
        if delta == 0 {
            return Err("duplicate metadata body");
        }
        owner = owner
            .checked_add(delta)
            .filter(|&n| (n as usize) < definitions)
            .ok_or("metadata body owner index out of bounds")?;
        let flags = input.byte()?;
        let index = input.compact_word()? as usize;
        let range = ranges
            .get_mut(index)
            .filter(|r| r.start != 0)
            .ok_or("invalid metadata body slot")?;
        bodies.push(BodyRow::new(owner, flags, std::mem::take(range), false)?);
    }
    Ok(bodies)
}

pub(super) fn read_inline(
    input: &mut Reader<'_>,
    bytes: &[u8],
    definitions: &[Range<u32>],
    next: &mut u32,
) -> WireResult<Vec<InlineRow>> {
    let count = input.count(9)?;
    let mut inline = Vec::with_capacity(count);
    for _ in 0..count {
        let owner = input.word()?;
        let parent = input.word()?;
        let range = payload_range(input, next)?;
        inline.push(InlineRow::checked(
            bytes,
            definitions,
            &inline,
            owner,
            parent,
            range,
        )?);
    }
    Ok(inline)
}

impl InlineRow {
    pub(super) fn checked(
        bytes: &[u8],
        definitions: &[Range<u32>],
        inline: &[InlineRow],
        owner: u32,
        parent: u32,
        range: Range<u32>,
    ) -> WireResult<Self> {
        let declaration = definitions
            .get(owner as usize)
            .ok_or("metadata inline owner index out of bounds")?;
        let tag = bytes
            .get(declaration.start as usize)
            .filter(|_| !declaration.is_empty())
            .ok_or("missing metadata inline owner declaration")?;
        if !matches!(
            item_kind(*tag)?.0,
            Kind::Function | Kind::Const | Kind::Static
        ) {
            return Err("invalid metadata inline owner");
        }
        if parent == INLINE_PROMOTION && item_kind(*tag)?.0 != Kind::Function {
            return Err("invalid metadata promotion owner");
        }
        if !matches!(parent, INLINE_ROOT | INLINE_PROMOTION)
            && inline
                .get(parent as usize)
                .is_none_or(|entry| entry.owner != owner || entry.parent == INLINE_PROMOTION)
        {
            return Err("invalid metadata inline parent");
        }
        Ok(Self {
            owner,
            parent,
            bytes: range,
        })
    }
}
