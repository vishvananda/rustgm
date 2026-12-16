use std::io::{self, BufWriter, Write};
use std::ops::Range;

use super::places::{Kind, Loan, Path, Places, Root, Step, offset};
use super::points::Points;
use super::state::State;
use super::{Check, Context, MAX_INSPECTION_WORDS, RegionWord, Site, StateWord};

#[derive(Default)]
pub(crate) struct LoanInspection {
    bodies: Vec<BodyOutput>,
    paths: Vec<Path>,
    loans: Vec<Loan>,
    blocks: Vec<BlockOutput>,
    regions: Vec<RegionWord>,
    states: Vec<StateWord>,
    points: u64,
}

#[derive(Default)]
struct BodyOutput {
    source: Option<Site>,
    paths: Range<usize>,
    loans: Range<usize>,
    blocks: Range<usize>,
    regions: Range<usize>,
    states: Range<usize>,
}

struct BlockOutput {
    statements: Range<u32>,
    reached: bool,
}

impl LoanInspection {
    pub(in crate::names::types::ir) fn empty(&mut self, source: Site) {
        self.bodies.push(BodyOutput {
            source: Some(source),
            ..BodyOutput::default()
        });
    }

    pub(super) fn record(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        places: &Places,
        regions: Vec<RegionWord>,
        state: &mut State,
    ) -> Check<()> {
        let words = self.states.len() + state.trace.len() + self.regions.len() + regions.len();
        if words > MAX_INSPECTION_WORDS {
            return Err("loan inspection exceeds 2000000 region and state words");
        }
        let mut body = BodyOutput {
            source: Some(cx.body.source),
            paths: self.paths.len()..0,
            loans: self.loans.len()..0,
            blocks: self.blocks.len()..0,
            regions: self.regions.len()..0,
            states: self.states.len()..0,
        };
        for path in places.visible_paths() {
            self.paths.push(path?);
        }
        for mut loan in places.loans.iter().copied() {
            loan.path = places.published(loan.path)?;
            self.loans.push(loan);
        }
        self.regions.extend(regions);
        self.states.append(&mut state.trace);
        self.points += u64::from(points.len());
        self.blocks.extend(
            cx.blocks()
                .iter()
                .zip(&points.reached)
                .map(|(block, &reached)| BlockOutput {
                    statements: block.statements.clone(),
                    reached,
                }),
        );
        body.paths.end = self.paths.len();
        body.loans.end = self.loans.len();
        body.blocks.end = self.blocks.len();
        body.regions.end = self.regions.len();
        body.states.end = self.states.len();
        self.bodies.push(body);
        Ok(())
    }

    pub(crate) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(out, "loans-crate 1")?;
        for (index, body) in self.bodies.iter().enumerate() {
            writeln!(
                out,
                "body {index} source={}",
                body.source
                    .ok_or(crate::source::Missing("loan body source"))?
            )?;
            self.write_body(&mut out, body)?;
            writeln!(out, "end-body")?;
        }
        out.write_all(b"eof ")?;
        self.write_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        writeln!(
            out,
            "bodies={} loans={} places={} points={} region_words={} state_words={}",
            self.bodies.len(),
            self.loans.len(),
            self.paths.len(),
            self.points,
            self.regions.len(),
            self.states.len()
        )
    }

    fn write_body(&self, out: &mut impl Write, body: &BodyOutput) -> io::Result<()> {
        for (index, path) in self.paths[body.paths.clone()].iter().enumerate() {
            write!(out, "  place p{index} root=")?;
            match path.root {
                Root::Local(id) => write!(out, "{id}")?,
                Root::Value(id) => write!(out, "{id}")?,
                Root::Static(id) => write!(out, "static:{}", id.index())?,
            }
            if let Some((parent, step)) = path.projection {
                write!(out, " parent={parent} ")?;
                write_step(out, step)?;
            }
            writeln!(out, " shared={}", path.shared)?;
        }
        for (index, loan) in self.loans[body.loans.clone()].iter().enumerate() {
            let kind = match loan.kind {
                Kind::Shared => "shared",
                Kind::Mutable => "mutable",
                Kind::TwoPhase => "two-phase",
            };
            writeln!(
                out,
                "  loan q{index} borrow={} place={} region=g{} kind={kind}",
                loan.value, loan.path, loan.region
            )?;
        }
        let mut point = 0;
        for (index, block) in self.blocks[body.blocks.clone()].iter().enumerate() {
            for statement in block.statements.clone() {
                writeln!(
                    out,
                    "  point t{point} block=b{index} at=s{statement} reachable={}",
                    block.reached
                )?;
                point += 1;
            }
            writeln!(
                out,
                "  point t{point} block=b{index} at=end reachable={}",
                block.reached
            )?;
            point += 1;
        }
        for &(region, word, bits) in &self.regions[body.regions.clone()] {
            writeln!(out, "  live-region g{region} word={word} bits={bits:016x}")?;
        }
        for &(point, word, live, activated) in &self.states[body.states.clone()] {
            writeln!(
                out,
                "  state t{point} word={word} live={live:016x} activated={activated:016x}"
            )?;
        }
        Ok(())
    }
}

fn write_step(out: &mut impl Write, step: Step) -> io::Result<()> {
    match step {
        Step::Deref(mutable) | Step::RawDeref(mutable) => {
            write!(out, "dereference mutable={mutable}")
        }
        Step::Tuple(field) => write!(out, "tuple-field={field}"),
        Step::Field(field) | Step::UnionField(field) => write!(out, "nominal-field={field}"),
        Step::Index(index) => write!(out, "index={}", offset(index)),
        Step::Range(start, end) => write!(out, "range={}..{}", offset(start), offset(end)),
        Step::FromEnd(offset, minimum) => write!(out, "from-end={offset} minimum={minimum}"),
        Step::Subslice(prefix, suffix) => write!(out, "subslice prefix={prefix} suffix={suffix}"),
        Step::Dynamic(value) => write!(out, "dynamic={value}"),
    }
}
