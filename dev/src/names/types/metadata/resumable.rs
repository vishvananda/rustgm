use super::{
    Checker, ClosureId, DeclarationReader, DefId, Exports, Graph, HashMap, ImportWork, Kind, List,
    NodeLink, Shape, Site, TypeId, TypedCrate, WireResult, instances, store,
};
use crate::fasthash::HashSet;
use crate::names::metadata::{BodyFlavor, BodyOwner, MetadataCapabilities};
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use crate::source::Missing;
use crate::source::output_index;
use store::Abi;

const FUTURE: u8 = 1;
const GENERATOR: u8 = 2;
const COROUTINE: u8 = 4;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct GeneratedBlockExport {
    pub(in crate::names::types) def: DefId,
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) site: Site,
    pub(in crate::names::types) facts: u32,
    pub(in crate::names::types) frame: TypeId,
    pub(in crate::names::types) signature: TypeId,
    pub(in crate::names::types) capture_projections: Option<u32>,
}

#[derive(Default)]
pub(super) struct GeneratedBlockExports {
    pub(super) blocks: HashMap<DefId, GeneratedBlockExport>,
    pub(super) children: HashMap<DefId, Vec<DefId>>,
    pub(super) bound_links: HashMap<DefId, Vec<(Site, NodeLink)>>,
    pub(super) closure_frames: HashMap<DefId, [Option<DefId>; 2]>,
}

impl GeneratedBlockExports {
    pub(super) fn publish(
        &self,
        graph: &Graph,
        parent: DefId,
        exports: &mut Exports,
        bodies: &mut HashMap<DefId, BodyFlavor>,
    ) {
        let authored = self.children.get(&parent).into_iter().flatten().copied();
        let closures = self
            .closure_frames
            .get(&parent)
            .into_iter()
            .flatten()
            .flatten()
            .copied();
        for def in authored.chain(closures) {
            exports.reference(graph, def);
            bodies.insert(
                def,
                BodyFlavor {
                    wraps: false,
                    generic: true,
                    const_: false,
                    owner: BodyOwner::GeneratedBlock,
                },
            );
        }
    }
}

impl TypedCrate {
    pub(super) fn metadata_async_closure_frames(
        &mut self,
        graph: &Graph,
        def: DefId,
        exports: &mut GeneratedBlockExports,
    ) -> FactResult<()> {
        if !MetadataCapabilities::from_options(&graph.source_options).resumable_bodies
            || self.async_closures.is_none()
        {
            return Ok(());
        }
        let closure = ClosureId::from_symbol(def, self.closure_count)
            .ok_or(Missing("async closure symbol"))?;
        if !self.is_async_closure(closure) {
            return Ok(());
        }
        let function = *self
            .closure_body(def)
            .ok_or(Missing("async closure body"))?;
        let source = function.source;
        let ty = self.exported_type(source)?;
        let (captured, borrowed) = self.environment(closure).map_or((0, 0), |env| {
            (
                env.fields.len(),
                env.fields.iter().filter(|field| !field.owned).count(),
            )
        });
        let callable = self.closure_kind(closure)?;
        let types = &mut self.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = types.get(function.signature)
        else {
            unreachable!()
        };
        let mut inputs = types.lists.get(parameters).to_vec();
        let receiver = (captured != 0).then(|| inputs[0]);
        let arguments = types.arguments.intern(&[result.into(), ty.into()]);
        let mut frames = [None; 2];
        for (mode, slot) in frames.iter_mut().enumerate() {
            let consuming = mode == 1;
            if !consuming && callable == crate::names::external::CallTrait::Once {
                continue;
            }
            let mut dereference = false;
            if let Some(receiver) = receiver {
                inputs[0] = if let Shape::Reference(_, _, referent) = types.get(receiver) {
                    dereference = !consuming;
                    if consuming { referent } else { receiver }
                } else {
                    receiver
                };
            }
            let parameters = types.lists.intern(&inputs);
            let signature = types.intern(Shape::Function {
                binders,
                parameters,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            });
            let frame = types.intern(Shape::Future(
                store::OpaqueId {
                    owner: function.def,
                    index: output_index(mode)?,
                },
                List::EMPTY,
                arguments,
            ));
            // These keys exist only in the export plan. The reader gives
            // the resume bodies ordinary imported declaration identities.
            let def = DefId::new(
                ClosureId::FIRST_SYMBOL
                    + self.closure_count as usize
                    + closure.0 as usize * 2
                    + mode,
            );
            exports.blocks.insert(
                def,
                GeneratedBlockExport {
                    def,
                    owner: function.def,
                    site: function.body,
                    facts: function.facts,
                    frame,
                    signature,
                    capture_projections: Some(output_index(
                        captured + borrowed + usize::from(dereference),
                    )?),
                },
            );
            *slot = Some(def);
        }
        exports.closure_frames.insert(function.def, frames);
        Ok(())
    }

    pub(super) fn local_frame_consumers(
        &self,
        graph: &Graph,
        closures: &HashMap<DefId, super::closure::ClosureOwner>,
    ) -> HashSet<DefId> {
        let helper = graph.role(Role::AsyncDropInPlace);
        if self.async_functions.is_none()
            && self.async_closures.is_none()
            && !helper.is_some_and(|helper| {
                self.links
                    .iter()
                    .any(|&(_, link)| self.frame_use_target(link) == Some(helper))
            })
        {
            return HashSet::default();
        }
        let resumable_bodies =
            MetadataCapabilities::from_options(&graph.source_options).resumable_bodies;
        let mut callers = HashMap::<DefId, Vec<DefId>>::default();
        let mut pending = Vec::new();
        for body in self.functions.iter().chain(&self.closures) {
            for &(_, link) in self.export_body_links(body.facts) {
                let Some(callee) = self.frame_use_target(link) else {
                    continue;
                };
                if Some(callee) == helper
                    || !resumable_bodies && self.async_function(callee).is_some()
                {
                    pending.push(body.def);
                } else if self.function_body(callee).is_some() {
                    callers.entry(callee).or_default().push(body.def);
                }
            }
        }
        for (&closure, owner) in closures {
            callers.entry(closure).or_default().push(owner.declaration);
            if ClosureId::from_symbol(closure, self.closure_count)
                .is_some_and(|id| self.is_async_closure(id))
            {
                pending.push(closure);
            }
        }
        let mut consumers = HashSet::default();
        while let Some(body) = pending.pop() {
            if consumers.insert(body)
                && let Some(parents) = callers.remove(&body)
            {
                pending.extend(parents);
            }
        }
        consumers
    }

    fn frame_use_target(&self, link: NodeLink) -> Option<DefId> {
        match link {
            NodeLink::Direct(def) => Some(def),
            NodeLink::Callable(item) | NodeLink::BoundCallable(item) => {
                if let Shape::Item(def, ..) = self.types.get(item) {
                    Some(def)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn metadata_generated_blocks(
        &mut self,
        graph: &Graph,
    ) -> FactResult<GeneratedBlockExports> {
        let mut exports = GeneratedBlockExports::default();
        if !MetadataCapabilities::from_options(&graph.source_options).resumable_bodies {
            return Ok(exports);
        }
        let owners: HashMap<_, _> = self
            .functions
            .iter()
            .chain(&self.closures)
            .map(|function| (function.facts, function.def))
            .collect();
        for (site, facts) in self.generator_sources()? {
            let Some(&owner) = owners.get(&facts) else {
                continue;
            };
            let frame = self.exported_type(site)?;
            let def = self
                .frame_owner(frame)
                .ok_or(Missing("generated frame owner"))?;
            let result = self.resumable_result(frame);
            let parameters = self.resumable_capture_types(def);
            let parameters = self.types.lists.intern(&parameters);
            let signature = self.types.intern(Shape::Function {
                binders: 0,
                parameters,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            });
            exports.blocks.insert(
                def,
                GeneratedBlockExport {
                    def,
                    owner,
                    site,
                    facts,
                    frame,
                    signature,
                    capture_projections: None,
                },
            );
            exports.children.entry(owner).or_default().push(def);
        }
        if let Some(calls) = &self.generated_bound_calls {
            let bodies: crate::fasthash::HashSet<_> = calls
                .values()
                .filter_map(|def| exports.blocks.get(def).map(|block| block.facts))
                .collect();
            for facts in bodies {
                for &(site, link) in self.export_body_links(facts) {
                    if matches!(link, NodeLink::BoundCallable(_))
                        && let Some(&frame) = calls.get(&site)
                    {
                        exports
                            .bound_links
                            .entry(frame)
                            .or_default()
                            .push((site, link));
                    }
                }
            }
        }
        Ok(exports)
    }
}

impl Checker<'_> {
    pub(super) fn read_generated_block_declaration(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let ordinal = input.row.word()?;
        let artifact = input.work.artifact(input.krate);
        // An opaque return type can reference the frame before the writer
        // reaches the closure that constructs it.
        let Some(flavor) = artifact.flavor(ordinal) else {
            return Err("invalid metadata generated block owner");
        };
        let owner = artifact.def(ordinal as usize);
        if (!flavor.has_code() && !flavor.closure()) || self.graph.def(owner).kind != Kind::Function
        {
            return Err("invalid metadata generated block owner");
        }
        let frame = input.ty(&mut self.typed)?;
        let signature = input.ty(&mut self.typed)?;
        let Shape::Function {
            binders,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
            ..
        } = self.typed.types.get(signature)
        else {
            return Err("invalid metadata generated block signature");
        };
        let valid_owner = if binders == 0 && self.typed.frame_owner(frame) == Some(def) {
            true
        } else if flavor.closure() {
            input.work.demand(owner);
            matches!(self.typed.types.get(frame), Shape::Future(id, ..)
                if id.owner == owner && id.index <= 1)
        } else {
            false
        };
        if !valid_owner || self.typed.resumable_result(frame) != result {
            return Err("invalid metadata generated block output");
        }
        input
            .work
            .generated_blocks
            .get_or_insert_with(Box::default)
            .insert(def, (owner, frame));
        self.demand_generated_contract(input.work, frame);
        self.typed.definitions[def.index()] = Some(self.typed.types.intern(Shape::Item(
            def,
            signature,
            List::EMPTY,
            List::EMPTY,
        )));
        self.typed
            .templates
            .insert(def, instances::Template::closure(owner, Vec::new()));
        Ok(())
    }

    fn demand_generated_contract(&self, work: &mut ImportWork<'_>, frame: TypeId) {
        let (kind, roles): (_, &[_]) = match self.typed.types.get(frame) {
            Shape::Future(..) if self.typed.await_variants.is_none() => (
                FUTURE,
                &[
                    Role::FuturePoll,
                    Role::Poll,
                    Role::PollReady,
                    Role::PollPending,
                ],
            ),
            Shape::Generator(..) if self.typed.generator_contract.is_none() => (
                GENERATOR,
                &[
                    Role::Iterator,
                    Role::IteratorNext,
                    Role::FusedIterator,
                    Role::OptionSome,
                    Role::OptionNone,
                ],
            ),
            Shape::Coroutine(..) if self.typed.coroutine_variants.is_none() => (
                COROUTINE,
                &[
                    Role::Coroutine,
                    Role::CoroutineResume,
                    Role::CoroutineState,
                    Role::CoroutineYield,
                    Role::CoroutineReturn,
                ],
            ),
            _ => return,
        };
        work.generated_contracts |= kind;
        for &role in roles {
            if let Some(def) = self.graph.role(role) {
                work.demand(def);
            }
        }
    }

    pub(super) fn finish_generated_contracts(
        &mut self,
        site: Site,
        work: &mut ImportWork<'_>,
    ) -> WireResult<()> {
        let kinds = std::mem::take(&mut work.generated_contracts);
        if kinds & FUTURE != 0 {
            self.require_poll_contract(site)
                .map_err(|_| "invalid metadata Future contract")?;
        }
        if kinds & GENERATOR != 0 {
            self.require_generator_contract(site)
                .map_err(|_| "invalid metadata Iterator contract")?;
        }
        if kinds & COROUTINE != 0 {
            self.require_coroutine_contract(site)
                .map_err(|_| "invalid metadata Coroutine contract")?;
        }
        Ok(())
    }
}
