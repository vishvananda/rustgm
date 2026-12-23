mod coexistence;
mod drop_origins;
mod guards;
mod liveness;
mod output;
mod places;
mod points;
mod provenance;
mod regions;
mod state;

use crate::fasthash::HashSet;

use super::super::{Result, TypedCrate, store::Shape};
use super::loan_inputs::{
    Budget, Check, LoanFacts, RegionWalk, RuntimeClasses, drop_regions::DropRegions,
};
use super::{
    AggregateOp, BOX_PAYLOAD, Block, BlockId, Body, BodyKind, BorrowKind, DefId, Instruction,
    Local, LocalId, LocalRole, Model, NodeId, PathId, Place, ProjectionKind, ReadKind, Rvalue,
    Site, SliceProjection, Statement, TemporaryEnd, Terminator, TypeId, Types, Value, ValueId,
};
use places::{Places, Root};

pub(super) use guards::BorrowedGuards;
pub(crate) use output::LoanInspection;

type RegionWord = (u32, u32, u64);
type StateWord = (u32, u32, u64, u64);
const MAX_INSPECTION_WORDS: usize = 2_000_000;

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

    /// A promoted temporary is constant storage, as rustc's promoted borrow
    /// is a constant. Borrowing it again accesses no storage, so a loop can
    /// pass `&mut []` to a `&'a mut [T]` while the last visit's loan lives.
    fn promoted(&self, place: Place) -> bool {
        matches!(place, Place::Temporary(temp) if self.model.promoted_temporaries
            .contains_key(&(self.body.values.first() + temp.index())))
    }

    fn reference_region(&self, id: ValueId, proof: &LoanFacts<'_>) -> Option<u32> {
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
    pub(super) fn verify_body(
        &mut self,
        typed: &TypedCrate,
        model: &Model,
        proof: &LoanFacts<'_>,
        inspection: Option<&mut LoanInspection>,
    ) -> Result<()> {
        let body = model.current_body()?;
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
        let report = |message| proof.error(body.source, message);
        self.places.build(&cx, proof, &mut budget).map_err(report)?;
        // In a call taking &'a [T<'a>], the temporary array and the
        // borrow of that array can share a region. Its destructor can
        // still use references in its elements after the call returns.
        // Track which loans reach the stored value, as for a replacement.
        let versioned = body.has(Body::REPLACEMENT_DROP)
            || body.has(Body::DESTRUCTION)
                && self.places.loans.iter().any(|loan| {
                    let path = self.places[loan.path];
                    let Root::Local(local) = path.root else {
                        return false;
                    };
                    let local = &cx.model.locals(body)[local.index()];
                    path.projection.is_none()
                        && matches!(local.role, LocalRole::Temporary(_))
                        && cx.types.has_regions(local.ty)
                        && cx.types.needs_drop(local.ty)
                });
        self.opaque_writes.clear();
        permissions(
            proof,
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
        self.points.build(cx.blocks()).map_err(report)?;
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
    proof: &LoanFacts<'_>,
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
                            return Err(proof.error(
                                cx.body.source.child(statement.source),
                                "cannot mutably borrow a guard binding",
                            ));
                        };
                        let path = &places[path];
                        if let Root::Local(local) = path.root
                            && matches!(
                                cx.model.locals(cx.body)[local.index()].role,
                                LocalRole::GuardView(_)
                            )
                        {
                            Some(if path.dereference {
                                "cannot modify a place protected by a live match guard"
                            } else {
                                "cannot mutably borrow a guard binding"
                            })
                        } else if path.shared
                            || matches!(path.root, Root::Static(def) if !proof.mutable_static(def))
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
                return Err(proof.error(cx.body.source.child(statement.source), problem));
            }
        }
    }
    Ok(())
}
