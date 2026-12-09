//! Callable equations preserve unresolved inputs and instantiate one signature binder.
pub(in crate::sema) mod asynchronous;
mod eligibility;
mod output;
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    support::call_traits::CallTrait,
    types::{
        RegionId,
        closure::{CallKind, ClosureId},
        infer::{self, Constructor, Context, TermId, arguments::Argument, predicates::Predicate},
    },
};
pub(in crate::sema) use eligibility::Eligibility;
pub(in crate::sema) use output::symbolic;
use std::ops::Range;

pub(in crate::sema) struct Matched {
    pub output: TermId,
    pub regions: Range<u32>,
    permission: Permission,
}

struct Opened {
    signature: Matched,
    inputs: TermId,
    expected: TermId,
}
impl Opened {
    fn equate_inputs(
        &self,
        store: &mut crate::types::Store,
        context: &mut Context,
    ) -> Result<(), infer::Error> {
        // Identical blocked projections need no reverse projection inference.
        context.equate_scoped_inputs(store, self.inputs, self.expected)
    }
}

enum Permission {
    Complete,
    Pending(ClosureId, CallKind),
}
impl Matched {
    /// Signature equations can precede capture analysis, but implementation
    /// evidence must wait for the body's immutable call permission.
    fn captures_permitted(
        &self,
        types: &crate::types::Store,
    ) -> Result<Option<bool>, infer::Error> {
        let Permission::Pending(id, required) = self.permission else {
            return Ok(Some(true));
        };
        let declaration = types
            .closure_declaration(id)
            .ok_or(infer::Error::InvalidIdentity)?;
        Ok(declaration.kind().map(|actual| actual.implements(required)))
    }
    pub fn permitted(
        &self,
        facts: &mut Declarations,
        context: &mut Context,
        goal: &Predicate,
    ) -> Result<Eligibility, String> {
        match self
            .captures_permitted(&facts.types)
            .map_err(|e| e.to_string())?
        {
            Some(false) => return Ok(Eligibility::Rejected),
            None => return Ok(Eligibility::Pending),
            Some(true) => {}
        }
        eligibility::for_goal(facts, context, goal)
    }
}

/// Run only in an isolated query. These equations do not grant trait permission
/// until the selector completes the original goal and retains lifetime evidence.
pub(in crate::sema) fn match_signature(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Predicate,
    first: u32,
) -> Result<Matched, infer::Error> {
    let opened = open_signature(facts, context, goal, SignatureUse::Direct, first)?;
    opened.equate_inputs(&mut facts.types, context)?;
    Ok(opened.signature)
}

/// Infer the output of a reference to an actual closure using the language's
/// reference forwarding rule. The original caller still has to prove the
/// complete associated equality and mutable or shared call permission.
pub(in crate::sema) fn match_output_signature(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Predicate,
    first: u32,
) -> Result<Matched, infer::Error> {
    let opened = open_signature(facts, context, goal, SignatureUse::Output, first)?;
    opened.equate_inputs(&mut facts.types, context)?;
    Ok(opened.signature)
}

#[derive(Clone, Copy)]
enum SignatureUse {
    Direct,
    Output,
    Deferred,
}

fn open_signature(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Predicate,
    use_: SignatureUse,
    first: u32,
) -> Result<Opened, infer::Error> {
    let (item, _) = goal
        .trait_arguments()
        .ok_or(infer::Error::InvalidIdentity)?;
    let kind = facts
        .associated
        .callable(DefId(item.0))
        .ok_or(infer::Error::InvalidIdentity)?;
    open_signature_as(facts, context, goal, kind, use_, first)
}

/// The signature equations are shared; the selecting protocol owns its actual
/// trait identity, capture permission and result obligations independently.
pub(in crate::sema) fn match_signature_as(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Predicate,
    kind: CallTrait,
    first: u32,
) -> Result<Matched, infer::Error> {
    let deferred = matches!(context.head(&facts.types, goal.subject())?,
        Some(Constructor::Closure(id, _)) if facts.types.closure_declaration(id).is_some_and(crate::types::closure::Declaration::deferred));
    let use_ = if deferred {
        SignatureUse::Deferred
    } else {
        SignatureUse::Direct
    };
    let opened = open_signature_as(facts, context, goal, kind, use_, first)?;
    opened.equate_inputs(&mut facts.types, context)?;
    Ok(opened.signature)
}

fn open_signature_as(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Predicate,
    kind: CallTrait,
    use_: SignatureUse,
    first: u32,
) -> Result<Opened, infer::Error> {
    let (_, arguments) = goal
        .trait_arguments()
        .ok_or(infer::Error::InvalidIdentity)?;
    let [Argument::Type(arguments)] = arguments else {
        return Err(infer::Error::InvalidIdentity);
    };
    let forward = matches!(use_, SignatureUse::Output)
        && goal.constness() == Some(crate::support::constness::Constness::Ordinary);
    let deferred = matches!(use_, SignatureUse::Deferred);
    let (signature, permission) =
        signature(facts, context, goal.subject(), kind, forward, deferred)?;
    let Some(Constructor::Function {
        bound_regions,
        parameters,
        unsafe_: false,
        convention: crate::types::callable::Convention::RUST,
    }) = context.head(&facts.types, signature)?
    else {
        return Err(infer::Error::Mismatch);
    };
    let end = first
        .checked_add(bound_regions)
        .filter(|end| *end < 0x8000_0000)
        .ok_or(infer::Error::Overflow)?;
    context.account_work(parameters as usize + bound_regions as usize + 1)?;
    let mut children = Vec::with_capacity(parameters as usize + 1);
    for index in 0..=parameters {
        children.push(context.child(&facts.types, signature, index as usize)?);
    }
    // One shared traversal preserves cross-parameter/output correlations and
    // prevents repeated rebuilding of a signature's shared subgraphs.
    let tuple = context.construct(Constructor::Tuple, &children)?;
    let regions = (first..end).map(RegionId).collect::<Vec<_>>();
    let tuple = context.substitute_regions(&mut facts.types, tuple, &regions)?;
    children.clear();
    for index in 0..parameters {
        children.push(context.child(&facts.types, tuple, index as usize)?);
    }
    Ok(Opened {
        signature: Matched {
            output: context.child(&facts.types, tuple, parameters as usize)?,
            regions: first..end,
            permission,
        },
        inputs: context.construct(Constructor::Tuple, &children)?,
        expected: *arguments,
    })
}

fn signature(
    facts: &Declarations,
    context: &mut Context,
    mut subject: TermId,
    mut required: CallTrait,
    forward: bool,
    deferred: bool,
) -> Result<(TermId, Permission), infer::Error> {
    let mut head = context.head(&facts.types, subject)?;
    if forward && matches!(head, Some(Constructor::Reference { .. })) {
        while let Some(Constructor::Reference { mutable, .. }) = head {
            required = required.referent(mutable).ok_or(infer::Error::Mismatch)?;
            context.account_work(1)?;
            subject = context.child(&facts.types, subject, 0)?;
            head = context.head(&facts.types, subject)?;
        }
        // Only the anonymous language closure's signature is authoritative
        // through a reference. A nominal or parameter needs its actual impl.
        if !matches!(head, Some(Constructor::Closure(..))) {
            return Err(infer::Error::Unresolved);
        }
    }
    match head {
        Some(Constructor::Function { .. }) => Ok((subject, Permission::Complete)),
        Some(Constructor::FunctionItem(item, _) | Constructor::FunctionItemArgs(item, _)) => {
            if facts.target_feature_functions.contains_key(&DefId(item.0))
                || crate::sema::target_features::has_imported(facts, DefId(item.0))
            {
                return Err(infer::Error::Mismatch);
            }
            Ok((
                context.child(&facts.types, subject, 0)?,
                Permission::Complete,
            ))
        }
        Some(Constructor::Closure(id, _)) => {
            let required = match required {
                CallTrait::Fn => CallKind::Shared,
                CallTrait::FnMut => CallKind::Mutable,
                CallTrait::FnOnce => CallKind::Once,
            };
            let declaration = facts
                .types
                .closure_declaration(id)
                .ok_or(infer::Error::InvalidIdentity)?;
            if declaration.deferred() != deferred {
                // The body Output is not the return type of an ordinary callable.
                return Err(infer::Error::Mismatch);
            }
            let permission = match declaration.kind() {
                None => Permission::Pending(id, required),
                Some(actual) if actual.implements(required) => Permission::Complete,
                Some(_) => return Err(infer::Error::Mismatch),
            };
            Ok((context.child(&facts.types, subject, 0)?, permission))
        }
        None | Some(Constructor::Reference { .. }) => Err(infer::Error::Unresolved),
        Some(_) => Err(infer::Error::Mismatch),
    }
}
