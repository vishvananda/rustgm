use super::{
    Body, BodyKind, Builder, Callee, DefId, End, HashMap, Lower, Operand, Procedure, SignatureId,
    Symbol, Ty, TypeId, ValueId,
};
use crate::names::types::caller::{CallSite, Position};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;

// Synthetic native-only declarations start below the intrinsic symbol range.
const FIRST_SHIM: usize = 1 << 28;

#[derive(Clone, Copy)]
pub(super) enum CallerOperand {
    Parameter(Operand),
    Location(u32),
}

impl CallerOperand {
    pub(super) fn emit(self, build: &mut Builder) -> Operand {
        match self {
            Self::Parameter(parameter) => parameter,
            Self::Location(global) => build.global_address(global),
        }
    }
}

#[derive(Default)]
pub(super) struct Shims {
    pub(super) symbols: HashMap<DefId, DefId>,
    pub(super) targets: Vec<DefId>,
}

pub(super) fn shim_ordinal(def: DefId, count: usize) -> Option<usize> {
    let index = def.index().checked_sub(FIRST_SHIM)?;
    (index < count).then_some(index)
}

impl Lower<'_> {
    // An imported template may also have a native provider. Direct calls
    // can use the template. Reified pointers and vtables need one address.
    pub(super) fn address_owner(&self, def: DefId) -> DefId {
        match self.source.instance_names.get(&def) {
            Some(&(owner, _)) if self.imports.contains_key(&owner) => owner,
            _ => def,
        }
    }

    pub(super) fn addressable_callable(&mut self, def: DefId) -> LowerResult<DefId> {
        let target = self.demand_rust(self.address_owner(def))?;
        if !self.source.tracks_caller(target) {
            return Ok(target);
        }
        let shims = self.caller_shims.get_or_insert_with(Box::default);
        if let Some(&shim) = shims.symbols.get(&target) {
            return Ok(shim);
        }
        let shim = DefId::new(FIRST_SHIM + shims.targets.len());
        shims.targets.push(target);
        shims.symbols.insert(target, shim);
        self.demand(Symbol::Rust(shim));
        Ok(shim)
    }

    pub(super) fn caller_shim_target(&self, def: DefId) -> Option<DefId> {
        let shims = self.caller_shims.as_ref()?;
        shims
            .targets
            .get(shim_ordinal(def, shims.targets.len())?)
            .copied()
    }

    pub(super) fn caller_shim(&mut self, shim: DefId, target: DefId) -> LowerResult<Procedure> {
        let (signature, tracked) = if let Some(body) = self.index[&target].body {
            let BodyKind::Function(ty) = self.source.model.bodies[body.get() as usize - 1].kind
            else {
                unreachable!()
            };
            (self.signature(ty)?, self.call_signature(ty, true)?)
        } else {
            let ty = self.imports[&target];
            if self.native[ty.index()].is_some() {
                (self.signature(ty)?, self.call_signature(ty, true)?)
            } else {
                let boundary = self
                    .import_signatures
                    .get(&target)
                    .copied()
                    .ok_or(Missing("imported caller shim signature"))?;
                let untracked = boundary
                    .untracked
                    .ok_or(Missing("imported caller shim untracked signature"))?;
                (untracked, boundary.procedure)
            }
        };
        let native = &self.program.signatures[signature.index()];
        let (arity, result, never) = (
            output_index(native.params.len())?,
            native.result,
            native.never,
        );
        let mut build = Builder::new(1);
        let definition = self
            .source
            .instance_names
            .get(&target)
            .map_or(target, |&(def, _)| def);
        let graph = self.caller_graph.ok_or(Missing("caller location graph"))?;
        let site = self
            .source
            .model
            .caller_definitions
            .as_deref()
            .and_then(|sites| sites.get(&definition))
            .copied()
            .map(CallSite::Imported)
            .or_else(|| graph.def(definition).site.map(CallSite::Local));
        let location = if let Some(site) = site {
            let (file, position) = site.resolve(graph, &self.source.text)?;
            self.reserve_caller(&file, position)?
        } else {
            self.reserve_caller("<unknown>", Position { line: 1, column: 1 })?
        };
        let caller = build.global_address(location);
        let args = (0..arity)
            .map(Operand::parameter)
            .chain(std::iter::once(caller));
        let result = build.call(Callee::Direct(Symbol::Rust(target)), tracked, result, args);
        build.end(if never {
            End::Unreachable
        } else {
            End::Return(result)
        });
        Ok(Procedure {
            symbol: Symbol::Rust(shim),
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn caller_operand(
        &mut self,
        body: &Body,
        source: super::super::NodeId,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        self.caller_at(body, source, Some(id), build)
    }

    pub(super) fn caller_at(
        &mut self,
        body: &Body,
        source: super::super::NodeId,
        id: Option<ValueId>,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        Ok(self.locate_caller(body, source, id)?.emit(build))
    }

    pub(super) fn locate_caller(
        &mut self,
        body: &Body,
        source: super::super::NodeId,
        id: Option<ValueId>,
    ) -> LowerResult<CallerOperand> {
        if let Some(caller) = self.caller_parameter {
            return Ok(CallerOperand::Parameter(caller));
        }
        let model = &self.source.model;
        let site = id
            .and_then(|id| model.caller_site(body.values.first() + id.index()))
            .map_or(
                CallSite::Local(body.source.child(source)),
                CallSite::Imported,
            );
        self.reserve_call_site(site)
    }

    pub(super) fn locate_frame_caller(&mut self, body: &Body) -> LowerResult<CallerOperand> {
        let imported = self
            .source
            .model
            .caller_definitions
            .as_ref()
            .and_then(|sites| sites.get(&body.def))
            .copied();
        if let Some(site) = imported {
            self.reserve_call_site(CallSite::Imported(site))
        } else {
            self.locate_caller(body, body.source.node, None)
        }
    }

    fn reserve_call_site(&mut self, site: CallSite) -> LowerResult<CallerOperand> {
        let (path, position) = site.resolve(
            self.caller_graph.ok_or(Missing("caller location graph"))?,
            &self.source.text,
        )?;
        Ok(CallerOperand::Location(
            self.reserve_caller(&path, position)?,
        ))
    }

    pub(super) fn append_caller_parameter(
        &mut self,
        ordinary: SignatureId,
    ) -> LowerResult<SignatureId> {
        let signature = &self.program.signatures[ordinary.index()];
        self.parameter_types
            .extend_from_slice(self.program.params(signature));
        self.parameter_types.push(Ty::Ptr);
        let id = self.program.signature(
            self.parameter_types.drain(..),
            signature.result,
            signature.never,
        )?;
        self.program.copy_signature_facts(ordinary, id, None, None);
        Ok(id)
    }

    pub(super) fn call_signature(&mut self, ty: TypeId, tracked: bool) -> LowerResult<SignatureId> {
        let ordinary = self.signature(ty)?;
        if !tracked {
            return Ok(ordinary);
        }
        if let Some(&id) = self
            .tracked_signatures
            .as_ref()
            .and_then(|signatures| signatures.get(&ty))
        {
            return Ok(id);
        }
        let id = self.append_caller_parameter(ordinary)?;
        let signatures = self.tracked_signatures.get_or_insert_with(Box::default);
        signatures.insert(ty, id);
        Ok(id)
    }
}
