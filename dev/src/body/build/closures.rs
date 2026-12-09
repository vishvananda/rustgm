//! Closure CFGs use source body identities and the same ownership/loan pipeline as functions.
use super::{
    Body, Builder, Declarations, Error, Owner, Program, Report, Scratch, Type, TypeId, ValueId,
    scopes,
};
use crate::{syntax::ast::NodeId, types::destruction::NeedsDrop};

pub(super) fn concrete(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    program: &mut Program,
    mut query: Option<&mut NeedsDrop>,
    template: &impl Fn(crate::resolve::model::DefId) -> bool,
    selection: crate::body::Selection,
) -> Result<(), Error> {
    // The bring-up profile reports every closure body this stage rejects.
    let mut deferral = crate::body::bringup::Deferral::new(crate::support::bringup::Stage::Cfg);
    for closure in facts.closures.all() {
        if closure.deferred().is_some() {
            continue;
        }
        if closure.owner().is_some_and(|owner| {
            !selection.includes(facts, owner)
                || facts.generics.has_parameters(owner)
                || template(owner)
                || crate::body::bringup::stubbed(report, facts, owner)
        }) {
            continue;
        }
        let built = deferral.admit(body(report, facts, scratch, closure, query.as_deref_mut()))?;
        if built.is_none() {
            // The failed construction left the shared scratch inside its body.
            *scratch = Scratch::new(facts);
        }
        program.bodies.extend(built);
    }
    deferral.finish()
}

/// Source closure bodies share one constructor across symbolic and concrete proof.
pub(super) fn body(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    closure: &crate::sema::closures::Body,
    query: Option<&mut NeedsDrop>,
) -> Result<Body, Error> {
    let Some(Type::Function { result, .. }) = facts.types.kind(closure.signature) else {
        return Err(report.body_error(closure.source, "missing closure signature"));
    };
    let scope_plan =
        scopes::closure_with_scratch(report, facts, closure, std::mem::take(&mut scratch.scopes))?;
    let mut body = Body::new(
        Owner::Closure {
            identity: closure.identity,
            signature: closure.signature,
            execution: closure.execution.map(|execution| execution.signature),
        },
        closure.semantic_source(),
        closure.internal_result.unwrap_or(result),
    );
    body.const_context = closure
        .check_const_source(report)
        .map_err(|error| report.body_error(closure.source, error))?;
    if facts
        .types
        .closure_declaration(closure.identity)
        .and_then(crate::types::closure::Declaration::constant)
        != Some(body.const_context)
    {
        return Err(report.body_error(
            closure.source,
            "closure body qualification differs from its actual type declaration",
        ));
    }
    let mut body = Builder::new(report, facts, scratch, body, scope_plan, query)?
        .run_root(closure.body.node, Some(closure.parameters))
        .map_err(|e| report.diagnostic(e))?;
    crate::body::constants::eligibility(report, facts, &body)?;
    crate::body::instantiate::close_inline_operands(facts, &mut body)
        .map_err(|e| report.body_error(closure.source, e))?;
    Ok(body)
}
pub(super) fn deferred(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    function: &crate::sema::model::Function,
    closure: &crate::sema::closures::Body,
    query: Option<&mut NeedsDrop>,
) -> Result<Body, Error> {
    let error = |message| report.body_error(closure.source, message);
    let future = facts
        .authored_async_body(function)
        .map_err(error)?
        .ok_or_else(|| error("lending body lacks its actual Future family"))?;
    let mut built = body(report, facts, scratch, closure, query)?;
    let constructor = future.identity;
    if !matches!(built.owner, Owner::Closure { identity, execution: Some(signature), .. }
        if identity == closure.identity && signature == future.signature)
        || built.result != future.output
    {
        return Err(error(
            "lending body changed its checked receiver or authored Output",
        ));
    }
    built.owner = Owner::AsyncBody {
        identity: constructor,
        future: future.future,
        signature: future.signature,
    };
    crate::body::coroutines::original(facts, &built).map_err(error)?;
    Ok(built)
}

impl Builder<'_> {
    pub(super) fn closure_value(&mut self, node: NodeId, ty: TypeId) -> Result<ValueId, Error> {
        self.environment_value(node, ty)
    }
}
