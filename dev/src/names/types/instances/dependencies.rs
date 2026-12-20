use super::{DefId, HashMap, NodeLink, Selection, Site, TypedCrate};

#[derive(Clone, Copy)]
pub(super) struct Kind(u8);

impl Kind {
    pub(super) fn raw(imported: bool) -> Self {
        Self(u8::from(imported))
    }

    pub(super) fn get(self, typed: &TypedCrate) -> &[(Site, NodeLink)] {
        if self.0 & 1 == 0 {
            &typed.links
        } else {
            &typed.imported_links
        }
    }

    pub(super) fn inline_skip(self, length: u32) -> u32 {
        if self.0 & 2 == 0 { length } else { 0 }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Range {
    pub(super) next: u32,
    pub(super) end: u32,
    pub(super) kind: Kind,
    pub(super) has_bound_call: bool,
}

impl Range {
    pub(super) fn raw(range: Option<(u32, u32, bool)>) -> Self {
        let (next, end, imported) = range.unwrap_or_default();
        Self {
            next,
            end,
            kind: Kind::raw(imported),
            has_bound_call: true,
        }
    }
}

#[derive(Default)]
pub(super) struct Index {
    ranges: HashMap<DefId, Range>,
    indices: Vec<u32>,
    resumes: Option<Box<HashMap<DefId, Range>>>,
}

impl Index {
    pub(super) fn template_count(&self) -> usize {
        self.ranges.len()
    }

    pub(super) fn original(&self, kind: Kind, offset: u32) -> u32 {
        if kind.0 & 2 == 0 {
            offset
        } else {
            self.indices[offset as usize]
        }
    }

    pub(super) fn template(&mut self, typed: &TypedCrate, def: DefId) -> Range {
        if let Some(&range) = self.ranges.get(&def) {
            return range;
        }
        let mut range = Range::raw(Selection::body_range(typed, def));
        range.has_bound_call = false;
        let links = range.kind.get(typed);
        let defer_bound = typed.async_function(def).is_some()
            && typed
                .imported_bodies
                .get(&def)
                .is_some_and(|body| body.has_bound_calls());
        let mut resume = Vec::new();
        let first = self.indices.len();
        let mut filtered = false;
        let mut index = range.next;
        while index < range.end {
            let link = links[index as usize].1;
            match link {
                NodeLink::Binding(_) | NodeLink::Control(_) => filtered = true,
                NodeLink::BoundCallable(_) if defer_bound => {
                    range.has_bound_call = true;
                    filtered = true;
                    resume.push(index);
                }
                link => {
                    range.has_bound_call |= matches!(link, NodeLink::BoundCallable(_));
                    self.indices.push(index);
                }
            }
            if let NodeLink::InlineConstant(length) = link {
                index += length;
                filtered |= length != 0;
            }
            index += 1;
        }
        // The original offsets identify imported bound receivers and their
        // call values. Index only filtered schedules and reuse them in order.
        if filtered {
            range.next = crate::arena_index::offset(first);
            range.end = crate::arena_index::offset(self.indices.len());
            range.kind.0 |= 2;
        } else {
            self.indices.truncate(first);
        }
        self.ranges.insert(def, range);
        if !resume.is_empty() {
            let next = crate::arena_index::offset(self.indices.len());
            self.indices.extend(resume);
            self.resumes.get_or_insert_with(Box::default).insert(
                def,
                Range {
                    next,
                    end: crate::arena_index::offset(self.indices.len()),
                    kind: Kind(range.kind.0 | 2),
                    has_bound_call: true,
                },
            );
        }
        range
    }

    pub(super) fn resume(&mut self, typed: &TypedCrate, def: DefId) -> Option<Range> {
        let body = typed.imported_bodies.get(&def)?;
        if typed.async_function(def).is_some() {
            // The constructor's walk discovers static callees. Receiver
            // adjustments instead belong to the poll instance's CFG.
            if !body.has_bound_calls() {
                return None;
            }
            self.template(typed, def);
            self.resumes.as_ref()?.get(&def).copied()
        } else {
            let (next, end) = body.links;
            (next != end).then(|| Range::raw(Some((next, end, true))))
        }
    }
}
