use crate::fasthash::HashMap;
use std::num::NonZeroU32;
use std::ops::Range;

use crate::source::{Offset, Source};

use super::definition::{Definition, Operator, RepeatId, Template, VariableId};
use super::matcher::{Event, Matched};
use super::{CaptureId, GeneratedIdent, Input, Piece, Position, Result, error, macro_index};

mod metavars;

type InstanceId = NonZeroU32;
type Parent = Option<InstanceId>;

pub(crate) struct Instance {
    pub(crate) parent: Parent,
    pub(crate) repeat: RepeatId,
    pub(crate) index: u32,
}

#[derive(Default)]
struct Group {
    first: usize,
    len: u32,
}

#[derive(Default)]
struct Bindings {
    captures: HashMap<(VariableId, Parent), CaptureId>,
    groups: HashMap<(RepeatId, Parent), u32>,
    ranges: Vec<Group>,
    order: Vec<Parent>,
    instances: Vec<Instance>,
}

impl Bindings {
    fn replay(definition: &Definition, matched: &Matched, offset: Offset) -> Result<Self> {
        let mut bindings = Self::default();
        let mut parent = None;
        for &event in &matched.events {
            match event {
                Event::Enter(repeat) => {
                    let id = macro_index(bindings.ranges.len(), offset)?;
                    let group = bindings.groups.entry((repeat, parent)).or_insert_with(|| {
                        bindings.ranges.push(Group::default());
                        id
                    });
                    let range = &mut bindings.ranges[*group as usize];
                    let index = range.len;
                    range.len = range
                        .len
                        .checked_add(1)
                        .ok_or_else(|| error(offset, "macro repetition exceeds its index limit"))?;
                    bindings.instances.push(Instance {
                        parent,
                        repeat,
                        index,
                    });
                    parent = NonZeroU32::new(macro_index(bindings.instances.len(), offset)?);
                }
                Event::Leave => {
                    let current =
                        parent.ok_or_else(|| error(offset, "unmatched end of macro repetition"))?;
                    parent = bindings.instances[current.get() as usize - 1].parent;
                }
                Event::Capture(variable, capture)
                    if definition.variables[variable as usize].used =>
                {
                    bindings.captures.insert((variable, parent), capture);
                }
                Event::Capture(..) => {}
            }
        }
        if !definition.rules[matched.rule].template_repeats
            && !definition
                .metavars
                .as_ref()
                .is_some_and(|program| program.uses_count)
        {
            return Ok(bindings);
        }
        let mut first = 0;
        for range in &mut bindings.ranges {
            range.first = first;
            first += range.len as usize;
        }
        bindings.order.resize(first, None);
        for (i, instance) in bindings.instances.iter().enumerate() {
            let group = bindings.groups[&(instance.repeat, instance.parent)];
            let first = bindings.ranges[group as usize].first;
            bindings.order[first + instance.index as usize] =
                NonZeroU32::new(macro_index(i + 1, offset)?);
        }
        Ok(bindings)
    }

    fn group(&self, repeat: RepeatId, parent: Parent) -> Option<&Group> {
        self.groups
            .get(&(repeat, parent))
            .map(|&id| &self.ranges[id as usize])
    }

    fn instance(
        &self,
        definition: &Definition,
        repeat: ParentRepeat,
        indices: &[u32],
        offset: Offset,
    ) -> Result<Parent> {
        let Some(id) = repeat else {
            return Ok(None);
        };
        let meta = &definition.repeats[id as usize];
        let parent = self.instance(definition, meta.parent, indices, offset)?;
        let missing = || error(offset, "missing matched instance for macro repetition");
        let group = self.group(id, parent).ok_or_else(missing)?;
        let &index = indices
            .get(meta.depth as usize)
            .filter(|&&i| i < group.len)
            .ok_or_else(missing)?;
        self.order[group.first + index as usize]
            .map(Some)
            .ok_or_else(missing)
    }
}

type ParentRepeat = Option<RepeatId>;

pub(crate) struct Transcribed {
    pub(crate) pieces: Vec<Piece>,
    pub(crate) instances: Vec<Instance>,
    pub(crate) generated: Vec<GeneratedIdent>,
}

pub(crate) fn transcribe(
    definition: &Definition,
    matched: &Matched,
    sources: (&Source, &Source, &Input),
    offset: Offset,
) -> Result<Transcribed> {
    let mut writer = Transcriber {
        definition,
        matched,
        sources,
        offset,
        bindings: Bindings::replay(definition, matched, offset)?,
        pieces: Vec::new(),
        generated: Vec::new(),
        indices: Vec::new(),
        lengths: definition
            .metavars
            .as_ref()
            .is_some_and(|program| program.uses_length)
            .then(Vec::new),
        work: 1_000_000,
    };
    writer.emit(definition.rules[matched.rule].template.clone())?;
    Ok(Transcribed {
        pieces: writer.pieces,
        generated: writer.generated,
        instances: writer.bindings.instances,
    })
}

struct Transcriber<'a> {
    definition: &'a Definition,
    matched: &'a Matched,
    sources: (&'a Source, &'a Source, &'a Input),
    bindings: Bindings,
    pieces: Vec<Piece>,
    generated: Vec<GeneratedIdent>,
    indices: Vec<u32>,
    lengths: Option<Vec<u32>>,
    offset: Offset,
    work: u32,
}

impl Transcriber<'_> {
    fn charge(&mut self, amount: u32) -> Result<()> {
        self.work = self
            .work
            .checked_sub(amount)
            .ok_or_else(|| error(self.offset, "macro transcription work limit exceeded"))?;
        Ok(())
    }

    fn emit(&mut self, range: Range<u32>) -> Result<()> {
        let mut pc = range.start;
        while pc < range.end {
            self.charge(1)?;
            let op = self.definition.template[pc as usize];
            pc += 1;
            match op {
                Template::Token(token) => self.pieces.push(Piece::Definition(token)),
                Template::Doc(id) => self.pieces.push(Piece::Doc(id)),
                Template::Crate(span) => self.pieces.push(Piece::Crate(span)),
                Template::Use(variable, marker) => self.substitute(variable, marker)?,
                Template::Metavar(id) => self.metavar(id)?,
                Template::Repeat(id) => {
                    let repeat = &self.definition.template_repeats[id as usize];
                    let count = self.count(repeat.drivers.clone())?;
                    if count == 0 && repeat.operator == Operator::Plus {
                        return Err(error(
                            self.offset,
                            "macro transcription must repeat at least once",
                        ));
                    }
                    self.charge(count)?;
                    if let Some(lengths) = &mut self.lengths {
                        lengths.push(count);
                    }
                    for index in 0..count {
                        if index != 0
                            && let Some(token) = repeat.separator
                        {
                            self.pieces.push(Piece::Definition(token));
                        }
                        self.indices.push(index);
                        self.emit(pc..repeat.end)?;
                        self.indices.pop();
                    }
                    if let Some(lengths) = &mut self.lengths {
                        lengths.pop();
                    }
                    pc = repeat.end;
                }
            }
        }
        Ok(())
    }

    fn count(&mut self, drivers: Range<u32>) -> Result<u32> {
        self.charge(drivers.end.saturating_sub(drivers.start))?;
        let mut count = None;
        for driver in drivers {
            let id = self.definition.drivers[driver as usize];
            let meta = &self.definition.repeats[id as usize];
            let parent =
                self.bindings
                    .instance(self.definition, meta.parent, &self.indices, self.offset)?;
            let len = self.bindings.group(id, parent).map_or(0, |group| group.len);
            if count.replace(len).is_some_and(|old| old != len) {
                return Err(error(
                    self.offset,
                    "metavariables repeat different numbers of times",
                ));
            }
        }
        count.ok_or_else(|| {
            error(
                self.offset,
                "template repetition has no repeating metavariable",
            )
        })
    }

    fn capture(&self, variable: VariableId) -> Result<CaptureId> {
        let info = &self.definition.variables[variable as usize];
        if info.repeat.is_some_and(|id| {
            self.definition.repeats[id as usize].depth as usize >= self.indices.len()
        }) {
            return Err(error(
                self.offset,
                "metavariable is still repeating at this depth",
            ));
        }
        let instance =
            self.bindings
                .instance(self.definition, info.repeat, &self.indices, self.offset)?;
        self.bindings
            .captures
            .get(&(variable, instance))
            .copied()
            .ok_or_else(|| error(self.offset, "missing capture for macro variable"))
    }

    fn substitute(&mut self, variable: VariableId, marker: u32) -> Result<()> {
        let id = self.capture(variable)?;
        let kind = self.definition.variables[variable as usize].kind;
        if kind.transparent() {
            let capture = &self.matched.captures[id as usize];
            self.charge(capture.end.index - capture.start.index)?;
            for index in capture.start.index..capture.end.index {
                let position = if index == capture.start.index {
                    capture.start
                } else {
                    Position::new(index)
                };
                let piece = if kind == crate::parser::FragmentKind::Lifetime {
                    debug_assert_eq!(position.byte, 0);
                    Piece::Lifetime(position.index, marker)
                } else {
                    Piece::Invocation(position)
                };
                self.pieces.push(piece);
            }
        } else {
            self.pieces.push(Piece::Opaque(id, marker));
        }
        Ok(())
    }
}
