mod coexistence;
mod drop_origins;
mod drop_regions;
mod guards;
mod liveness;
mod output;
mod places;
mod points;
mod provenance;
mod regions;
mod state;

use crate::fasthash::HashSet;

use super::super::{Result, TypedCrate, regions::Proof, store::Shape};
use super::*;
use crate::names::Graph;
use places::{Places, Root};

pub(super) use guards::BorrowedGuards;
pub(crate) use output::LoanInspection;

type Check<T> = std::result::Result<T, &'static str>;
type RegionWord = (u32, u32, u64);
type StateWord = (u32, u32, u64, u64);
const MAX_INSPECTION_WORDS: usize = 2_000_000;

struct Budget(usize);

impl Budget {
    fn charge(&mut self, work: usize) -> Check<()> {
        self.0 = self
            .0
            .checked_sub(work)
            .ok_or("loan work budget exhausted")?;
        Ok(())
    }
}

pub(super) struct Context<'a> {
    pub(super) types: &'a Types,
    pub(super) aggregates: &'a super::super::aggregates::Aggregates,
    pub(super) model: &'a Model,
    pub(super) body: &'a Body,
}

impl Context<'_> {
    fn blocks(&self) -> &[Block] {
        self.model.blocks(self.body)
    }

    fn value(&self, id: ValueId) -> &Value {
        self.model.value(self.body, id)
    }

    fn reference_region(&self, id: ValueId, proof: &Proof) -> Option<u32> {
        match self.types.get(self.value(id).ty) {
            Shape::Reference(_, region, _) => proof.resolve(region),
            _ => None,
        }
    }

    fn arguments(&self, args: super::CallOperands) -> &[ValueId] {
        self.model.call_operands(args)
    }
}

#[derive(Default)]
pub(super) struct Verifier {
    points: points::Points,
    liveness: liveness::Liveness,
    regions: regions::Regions,
    places: places::Places,
    state: state::State,
    drop_facts: drop_origins::DropFacts,
    opaque_writes: HashSet<TypeId>,
}

impl Verifier {
    pub(super) fn body(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        proof: &Proof,
        inspection: Option<&mut LoanInspection>,
    ) -> Result<()> {
        let body = model.bodies.last().unwrap();
        if model.reference_operation.is_none() {
            if let Some(out) = inspection {
                out.empty(body.source);
            }
            return Ok(());
        }
        let cx = Context {
            types: &typed.types,
            aggregates: &typed.aggregates,
            model,
            body,
        };
        let mut budget = Budget(32_000_000);
        let report = |message| graph.type_diagnostic(body.source, message);
        self.places.build(&cx, proof, &mut budget).map_err(report)?;
        let versioned = body.has(Body::REPLACEMENT_DROP);
        self.opaque_writes.clear();
        permissions(
            graph,
            &cx,
            &self.places,
            versioned.then_some(&mut self.opaque_writes),
        )?;
        if !body.has(Body::BORROWS) {
            if let Some(out) = inspection {
                out.empty(body.source);
            }
            return Ok(());
        }
        self.points.build(cx.blocks());
        self.regions
            .start(proof, versioned, inspection.is_some())
            .map_err(report)?;
        self.liveness
            .seed(
                &cx,
                typed,
                proof,
                &self.points,
                &mut self.regions,
                &self.places,
                &mut self.drop_facts,
                &self.opaque_writes,
                &mut budget,
            )
            .map_err(report)?;
        self.regions.solve(&mut budget).map_err(report)?;
        self.state.verify(
            graph,
            &cx,
            (typed, proof),
            &self.points,
            &self.regions,
            &self.drop_facts,
            &mut self.places,
            &mut budget,
            inspection.is_some(),
        )?;
        if let Some(out) = inspection {
            let regions = self.regions.snapshot(self.points.len()).map_err(report)?;
            out.record(&cx, &self.points, &self.places, regions, &mut self.state)
                .map_err(report)?;
        }
        Ok(())
    }
}

fn permissions(
    graph: &Graph,
    cx: &Context<'_>,
    places: &Places,
    mut opaque_writes: Option<&mut HashSet<TypeId>>,
) -> Result<()> {
    for block in cx.blocks() {
        for statement in cx.model.statements(block) {
            if let Some(writes) = opaque_writes.as_deref_mut()
                && let Some(ty) = drop_origins::Origins::opaque_write(cx, statement.kind)
            {
                writes.insert(ty);
            }
            let problem = match statement.kind {
                Instruction::Eval(id) => {
                    if let Rvalue::Borrow(place, borrow) = cx.value(id).kind
                        && borrow.mutable()
                    {
                        let Some(path) = places.existing(place) else {
                            return Err(graph.type_diagnostic(
                                cx.body.source.child(statement.source),
                                "cannot mutably borrow a guard binding",
                            ));
                        };
                        let path = &places[path];
                        if path.shared
                            || matches!(path.root, Root::Static(def) if !graph.mutable_static(def))
                                && !path.dereference
                        {
                            Some("cannot mutably borrow shared or static storage")
                        } else if let Root::Local(local) = path.root
                            && !path.dereference
                            && !matches!(borrow, super::BorrowKind::UniqueCapture)
                            && !cx.model.locals(cx.body)[local.index()].mutable
                        {
                            Some("cannot mutably borrow an immutable local")
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                Instruction::Store(place, _) => places
                    .existing(place)
                    .filter(|&id| places[id].shared)
                    .map(|_| "cannot assign through a shared reference"),
                _ => None,
            };
            if let Some(problem) = problem {
                return Err(graph.type_diagnostic(cx.body.source.child(statement.source), problem));
            }
        }
    }
    Ok(())
}
