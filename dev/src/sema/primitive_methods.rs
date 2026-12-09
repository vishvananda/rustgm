//! Canonical method descriptors are language evidence, never invented source impls.
use super::model::Declarations;
use crate::{
    lex::token::Punctuation,
    resolve::{model::DefId, unit::NodeKey},
    support::language_hooks::Hook,
    types::{
        Kind, Primitive, RegionId, TypeId,
        arguments::Argument,
        callable::Convention,
        infer::{self, Constructor, Context, predicates::Predicate},
        instance::Instance,
    },
};
mod domains;
mod equatable;
mod ordering;
mod referential;
mod sequences;
use crate::support::hash::HashMap;
use domains::comparison_candidate;
pub(in crate::sema) use ordering::register_ordering;
#[cfg(test)]
#[path = "../../tests/invariants/primitive_factories.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Assignment,
    ValueBinary,
    Comparison,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rhs {
    Owned,
    SharedReference,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Arithmetic(Hook),
    Comparison(crate::support::comparisons::Comparison),
    Ordering(crate::support::comparisons::Comparison),
    DerivedEquality(crate::support::comparisons::Comparison),
    References(crate::support::comparisons::Comparison),
    Sequences(crate::support::comparisons::Comparison),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scalars {
    pub left: Primitive,
    pub right: Primitive,
    pub rhs: Rhs,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sequence {
    Array,
    Slice,
    SharedSlice,
    MutableSlice,
    Str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operands {
    Scalars(Scalars),
    Derived(crate::types::ItemId),
    References {
        left_mutable: bool,
        right_mutable: bool,
    },
    Sequences {
        left: Sequence,
        right: Sequence,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Descriptor {
    operation: Operation,
    operands: Operands,
}
impl Descriptor {
    fn arguments(self, arguments: &[Argument]) -> Result<[TypeId; 2], &'static str> {
        match arguments {
            [Argument::Type(subject), Argument::Type(right)] => Ok([*subject, *right]),
            [Argument::Type(subject)]
                if matches!(
                    self.operation,
                    Operation::Comparison(crate::support::comparisons::Comparison::Ord)
                        | Operation::Ordering(crate::support::comparisons::Comparison::Ord)
                        | Operation::References(crate::support::comparisons::Comparison::Ord)
                        | Operation::Sequences(crate::support::comparisons::Comparison::Ord)
                ) =>
            {
                Ok([*subject, *subject])
            }
            _ => Err("primitive method has incorrect generic arguments"),
        }
    }
    pub(crate) fn operand_type(
        self,
        facts: &Declarations,
        primitive: Primitive,
    ) -> Result<TypeId, &'static str> {
        let scalar = self.scalars()?;
        if matches!(self.operation, Operation::Ordering(_)) {
            if self.form() != Form::Comparison
                || scalar.rhs != Rhs::Owned
                || scalar.left != Primitive::I8
                || scalar.right != Primitive::I8
            {
                return Err("Ordering descriptor has invalid discriminant operation types");
            }
            ordering::subject(facts)
        } else {
            Ok(TypeId::primitive(primitive))
        }
    }
    pub(crate) fn sequence_default(self, member: crate::support::comparisons::Method) -> bool {
        matches!(self.operation, Operation::Sequences(_))
            && (member == crate::support::comparisons::Method::Ne || member.relation())
            || matches!(self.operation, Operation::DerivedEquality(_))
                && member == crate::support::comparisons::Method::Ne
    }
    pub(crate) fn nominal(self) -> bool {
        matches!(self.operation, Operation::Ordering(_))
    }
    pub(crate) const fn form(self) -> Form {
        match self.operation {
            Operation::Arithmetic(hook) if hook.assignment() => Form::Assignment,
            Operation::Arithmetic(_) => Form::ValueBinary,
            Operation::Comparison(_)
            | Operation::Ordering(_)
            | Operation::DerivedEquality(_)
            | Operation::References(_)
            | Operation::Sequences(_) => Form::Comparison,
        }
    }
    pub(crate) fn scalars(self) -> Result<Scalars, &'static str> {
        match self.operands {
            Operands::Scalars(scalars) => Ok(scalars),
            Operands::References { .. } | Operands::Sequences { .. } | Operands::Derived(_) => {
                Err("reference operands are not scalar operation types")
            }
        }
    }
    pub(crate) fn operator(self) -> Result<Punctuation, &'static str> {
        match self.operation {
            Operation::Arithmetic(hook) => operator(hook),
            Operation::Comparison(_)
            | Operation::Ordering(_)
            | Operation::DerivedEquality(_)
            | Operation::References(_)
            | Operation::Sequences(_) => Ok(Punctuation::EqualEqual),
        }
    }
    fn validate_comparison(
        self,
        facts: &Declarations,
        definition: DefId,
        result: TypeId,
    ) -> Result<Option<crate::support::comparisons::Method>, &'static str> {
        let comparison = facts.associated.comparison_method(definition);
        if matches!(self.operation, Operation::Sequences(_))
            && !matches!(
                (self.operation, comparison),
                (
                    Operation::Sequences(crate::support::comparisons::Comparison::PartialEq),
                    Some(crate::support::comparisons::Method::Eq)
                ) | (
                    Operation::Sequences(crate::support::comparisons::Comparison::PartialOrd),
                    Some(crate::support::comparisons::Method::PartialCmp)
                ) | (
                    Operation::Sequences(crate::support::comparisons::Comparison::Ord),
                    Some(crate::support::comparisons::Method::Cmp)
                )
            )
        {
            return Err("sequence factory requires its exact primary comparison member");
        }
        if comparison.is_some_and(|method| {
            !matches!(
                method,
                crate::support::comparisons::Method::Cmp
                    | crate::support::comparisons::Method::PartialCmp
            )
        }) && result != TypeId::primitive(Primitive::Bool)
        {
            return Err("primitive relation result is not bool");
        }
        Ok(comparison)
    }
    fn member(
        self,
        facts: &Declarations,
        definition: DefId,
    ) -> Result<(NodeKey, Punctuation), &'static str> {
        let owner = facts
            .associated
            .trait_owner(definition)
            .ok_or("primitive method has no canonical trait owner")?;
        let operator = match self.operation {
            Operation::Arithmetic(hook)
                if facts.associated.operation(owner) == Some((hook, definition)) =>
            {
                operator(hook)?
            }
            Operation::Comparison(kind)
            | Operation::Ordering(kind)
            | Operation::DerivedEquality(kind)
            | Operation::References(kind)
            | Operation::Sequences(kind)
                if facts.associated.comparison(owner) == Some(kind) =>
            {
                use crate::support::comparisons::Method;
                let method = facts
                    .associated
                    .comparison_method(definition)
                    .ok_or("comparison member is not canonical")?;
                if method.owner() != kind {
                    return Err("comparison member has different trait owner");
                }
                match method {
                    Method::Eq | Method::PartialCmp | Method::Cmp => Punctuation::EqualEqual,
                    Method::Ne => Punctuation::BangEqual,
                    Method::Lt => Punctuation::Less,
                    Method::Le => Punctuation::LessEqual,
                    Method::Gt => Punctuation::Greater,
                    Method::Ge => Punctuation::GreaterEqual,
                    Method::Min | Method::Max | Method::Clamp => {
                        return Err(
                            "owned comparison helper requires its checked provided original",
                        );
                    }
                }
            }
            _ => return Err("primitive descriptor differs from canonical method identity"),
        };
        let source = facts
            .associated
            .language_origin(owner)
            .ok_or("primitive method has no library origin")?;
        Ok((source, operator))
    }
    fn validate_receiver(
        self,
        facts: &Declarations,
        receiver: TypeId,
        result: TypeId,
        bound_regions: u32,
    ) -> Result<TypeId, &'static str> {
        let scalar = self.scalars()?;
        let left = self.operand_type(facts, scalar.left)?;
        let valid = match self.form() {
            Form::Assignment => {
                matches!(self.operation,Operation::Arithmetic(hook) if hook.assignment())
                    && bound_regions == 1
                    && result == TypeId::UNIT
                    && matches!(facts.types.kind(receiver), Some(Kind::Reference { referent, mutable:true, region })
                    if referent == left && region == RegionId::bound(0,0)?)
            }
            Form::Comparison => {
                matches!(
                    self.operation,
                    Operation::Comparison(
                        crate::support::comparisons::Comparison::PartialEq
                            | crate::support::comparisons::Comparison::PartialOrd
                            | crate::support::comparisons::Comparison::Ord
                    ) | Operation::Ordering(
                        crate::support::comparisons::Comparison::PartialEq
                            | crate::support::comparisons::Comparison::PartialOrd
                            | crate::support::comparisons::Comparison::Ord
                    )
                ) && scalar.rhs == Rhs::Owned
                    && bound_regions == 2
                    && matches!(facts.types.kind(receiver),Some(Kind::Reference{referent,mutable:false,region}) if referent==left && region==RegionId::bound(0,0)?)
            }
            Form::ValueBinary => {
                matches!(self.operation,Operation::Arithmetic(hook) if value_rhs(hook, scalar.rhs))
                    && bound_regions == 0
                    && receiver == left
                    && result == left
            }
        };
        if !valid {
            return Err("primitive method receiver or result differs from descriptor");
        }
        Ok(left)
    }
    pub(in crate::sema) fn output(
        self,
        facts: &Declarations,
        item: crate::types::ItemId,
        family: crate::types::GenericArgs,
    ) -> Result<TypeId, &'static str> {
        let scalar = self.scalars()?;
        let owner = facts
            .types
            .projection_schema(item)
            .ok_or("primitive result requires a declared projection")?
            .trait_item;
        if self.form() != Form::ValueBinary
            || !matches!(self.operation,Operation::Arithmetic(hook) if value_rhs(hook, scalar.rhs))
            || family != crate::types::GenericArgs::EMPTY
            || facts.associated.member_owner(DefId(item.0)) != Some(DefId(owner.0))
            || !facts
                .associated
                .operation(DefId(owner.0))
                .is_some_and(|(hook, _)| self.operation == Operation::Arithmetic(hook))
            || !super::scalar::binary(self.operator()?, scalar.left, scalar.right)
        {
            return Err("primitive evidence applies only to its canonical Output member");
        }
        Ok(TypeId::primitive(scalar.left))
    }
    fn signature(
        self,
        facts: &mut Declarations,
        signature: TypeId,
    ) -> Result<TypeId, &'static str> {
        if self.form() != Form::ValueBinary {
            return Ok(signature);
        }
        let Some(Kind::Function {
            parameters,
            result,
            unsafe_,
            convention,
            bound_regions,
        }) = facts.types.kind(signature)
        else {
            return Err("primitive template is not callable");
        };
        let Some(Kind::Projection(application)) = facts.types.kind(result) else {
            return Err("primitive template has no canonical Output projection");
        };
        let result = self.output(facts, application.item, application.arguments)?;
        facts.types.intern(Kind::Function {
            parameters,
            result,
            unsafe_,
            convention,
            bound_regions,
        })
    }
}
fn operator(hook: Hook) -> Result<Punctuation, &'static str> {
    Ok(match hook {
        Hook::Add | Hook::AddAssign => Punctuation::Plus,
        Hook::Sub | Hook::SubAssign => Punctuation::Minus,
        Hook::Mul | Hook::MulAssign => Punctuation::Star,
        Hook::Div | Hook::DivAssign => Punctuation::Slash,
        Hook::Rem | Hook::RemAssign => Punctuation::Percent,
        Hook::BitAnd | Hook::BitAndAssign => Punctuation::And,
        Hook::BitOr | Hook::BitOrAssign => Punctuation::Or,
        Hook::BitXor | Hook::BitXorAssign => Punctuation::Caret,
        Hook::Shl | Hook::ShlAssign => Punctuation::ShiftLeft,
        Hook::Shr | Hook::ShrAssign => Punctuation::ShiftRight,
        _ => return Err("primitive descriptor is not a supported operation"),
    })
}

fn value_binary(hook: Hook) -> bool {
    matches!(
        hook,
        Hook::Add
            | Hook::Sub
            | Hook::Mul
            | Hook::Div
            | Hook::Rem
            | Hook::BitAnd
            | Hook::BitOr
            | Hook::BitXor
            | Hook::Shl
            | Hook::Shr
    )
}
fn value_rhs(hook: Hook, rhs: Rhs) -> bool {
    value_binary(hook) && (rhs == Rhs::Owned || matches!(hook, Hook::Add | Hook::Sub))
}
pub(in crate::sema) fn supported(hook: Hook) -> bool {
    hook.assignment() || value_binary(hook)
}

pub(in crate::sema) enum Candidate {
    Unrelated,
    Deferred,
    Present(Descriptor),
    Conditional {
        descriptor: Descriptor,
        prerequisite: Predicate,
    },
}
pub(in crate::sema) fn candidate(
    facts: &Declarations,
    context: &mut Context,
    goal: &Predicate,
    selecting: bool,
) -> Result<Candidate, infer::Error> {
    let Some((item, arguments)) = goal.trait_arguments() else {
        return Ok(Candidate::Unrelated);
    };
    if let Some(kind) = facts.associated.comparison(DefId(item.0)) {
        return comparison_candidate(facts, context, goal, kind, arguments, selecting);
    }
    let Some((hook, _)) = facts
        .associated
        .operation(DefId(item.0))
        .filter(|(kind, _)| supported(*kind))
    else {
        return Ok(Candidate::Unrelated);
    };
    let [crate::types::infer::arguments::Argument::Type(right)] = arguments else {
        return Err(infer::Error::InvalidIdentity);
    };
    let left = match context.head(&facts.types, goal.subject())? {
        Some(Constructor::Primitive(primitive)) => Some(primitive),
        None => None,
        _ => return Ok(Candidate::Unrelated),
    };
    let (right, rhs) = match context.head(&facts.types, *right)? {
        Some(Constructor::Primitive(primitive)) => (Some(primitive), Rhs::Owned),
        Some(Constructor::Reference { mutable: false, .. }) => {
            let referent = context.child(&facts.types, *right, 0)?;
            if let Some(left) = left
                && matches!(hook, Hook::Add | Hook::Sub)
            {
                // Literal numeric domains may narrow in this isolated candidate;
                // unconstrained/nominal RHS still belongs to ordinary impl search.
                domains::infer_numeric(facts, context, referent, left, false)?;
            }
            match context.head(&facts.types, referent)? {
                Some(Constructor::Primitive(primitive)) => (Some(primitive), Rhs::SharedReference),
                None => (None, Rhs::SharedReference),
                _ => return Ok(Candidate::Unrelated),
            }
        }
        None => (None, Rhs::Owned),
        _ => return Ok(Candidate::Unrelated),
    };
    // A rigid nonprimitive operand excludes builtin evidence even if the other
    // operand is still an unsuffixed scalar. Preserve a selected user impl.
    let (Some(left), Some(right)) = (left, right) else {
        return Ok(Candidate::Deferred);
    };
    let form = if hook.assignment() {
        Form::Assignment
    } else {
        Form::ValueBinary
    };
    if form == Form::ValueBinary && !value_rhs(hook, rhs) {
        return Ok(Candidate::Unrelated);
    }
    let op = operator(hook).map_err(|_| infer::Error::InvalidIdentity)?;
    Ok(if super::scalar::binary(op, left, right) {
        Candidate::Present(Descriptor {
            operation: Operation::Arithmetic(hook),
            operands: Operands::Scalars(Scalars { left, right, rhs }),
        })
    } else {
        Candidate::Unrelated
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Selected {
    instance: Instance,
    descriptor: Descriptor,
}
#[derive(Clone, Copy)]
pub(crate) enum Compound {
    None,
    References([TypeId; 2]),
    Sequences([TypeId; 2]),
    Derived(TypeId),
}
pub(crate) struct Validated {
    pub definition: DefId,
    pub source: NodeKey,
    pub signature: TypeId,
    pub receiver: TypeId,
    pub right: TypeId,
    pub result: TypeId,
    pub operator: Punctuation,
    pub comparison: Option<crate::support::comparisons::Method>,
    pub compound: Compound,
}
impl Selected {
    pub(crate) const fn instance(self) -> Instance {
        self.instance
    }
    pub(crate) const fn descriptor(self) -> Descriptor {
        self.descriptor
    }
    pub(crate) fn validate(self, facts: &mut Declarations) -> Result<Validated, &'static str> {
        let Some(Kind::FunctionItem {
            item,
            signature,
            arguments,
        }) = facts.types.kind(self.instance.ty())
        else {
            return Err("primitive method requires a function item");
        };
        let definition = DefId(item.0);
        let (source, operator) = self.descriptor.member(facts, definition)?;
        let Some(Kind::Function {
            parameters,
            result,
            unsafe_: false,
            convention: Convention::RUST,
            bound_regions,
        }) = facts.types.kind(signature)
        else {
            return Err("primitive method signature permissions differ from its contract");
        };
        let parameters = facts
            .types
            .list(parameters)
            .ok_or("missing primitive method parameters")?;
        let [receiver, physical_right] = parameters else {
            return Err("primitive method has incorrect arity");
        };
        let (receiver, physical_right) = (*receiver, *physical_right);

        let arguments = facts
            .types
            .arguments(arguments)
            .ok_or("missing primitive method arguments")?
            .collect::<Vec<_>>();
        let [subject, right] = self.descriptor.arguments(&arguments)?;
        let compound = if let Operation::References(kind) = self.descriptor.operation {
            referential::validate(
                facts,
                self.descriptor,
                kind,
                [subject, right],
                [receiver, physical_right],
                bound_regions,
            )?;
            Compound::References([subject, right])
        } else if let Operation::Sequences(kind) = self.descriptor.operation {
            sequences::validate(
                facts,
                self.descriptor,
                kind,
                [subject, right],
                [receiver, physical_right],
                bound_regions,
            )?;
            Compound::Sequences([subject, right])
        } else if let Operation::DerivedEquality(kind) = self.descriptor.operation {
            equatable::validate(
                facts,
                self.descriptor,
                kind,
                [subject, right],
                [receiver, physical_right],
                bound_regions,
            )?;
            Compound::Derived(subject)
        } else {
            domains::validate_scalars(
                facts,
                self.descriptor,
                [subject, right],
                [receiver, physical_right],
                signature,
            )?;
            Compound::None
        };
        validate_substitution(facts, self.descriptor, item, signature, &arguments)?;
        let comparison = self
            .descriptor
            .validate_comparison(facts, definition, result)?;
        Ok(Validated {
            definition,
            source,
            signature,
            receiver,
            right: physical_right,
            result,
            operator,
            comparison,
            compound,
        })
    }
}
fn validate_substitution(
    facts: &mut Declarations,
    descriptor: Descriptor,
    item: crate::types::ItemId,
    signature: TypeId,
    arguments: &[Argument],
) -> Result<(), &'static str> {
    let callable = facts
        .lifetimes
        .callables
        .get(item)
        .ok_or("primitive method has no canonical callable template")?;
    let template = callable.signature;
    let parameters = facts
        .lifetimes
        .callables
        .generic_parameters(item)
        .ok_or("primitive method has no canonical generic parameters")?;
    if callable.parameters != 0 || parameters.len() != arguments.len() {
        return Err("primitive method generic arguments differ from callable template");
    }
    let bindings = parameters
        .iter()
        .copied()
        .zip(arguments.iter().copied())
        .collect::<Vec<_>>();
    let mut substitution = crate::types::substitute::Bound::parameters(&facts.types, &bindings)?;
    let substituted = substitution.apply(&mut facts.types, template)?;
    let substituted = descriptor.signature(facts, substituted)?;
    if substituted != signature {
        return Err("primitive method signature differs from canonical scoped substitution");
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum Entry {
    Primitive(Selected),
    Future(crate::sema::coroutine_methods::FutureMethod),
    Generator(crate::sema::dispatch::GeneratorMethod),
    Lending(crate::sema::lending_methods::Method),
}
// Actual cold scalar payload stays12; the shared discriminated row is measured.
#[cfg(test)]
const _: [(); 12] = [(); size_of::<Selected>()];
#[cfg(test)]
const _: [(); 16] = [(); size_of::<Entry>()];
#[cfg(test)]
const _: [(); 20] = [(); size_of::<(Instance, Entry)>()];
#[derive(Default)]
pub(crate) struct Registry {
    selected: HashMap<Instance, Entry>,
    work: usize,
    bytes: usize,
}
#[cfg(test)]
const _: [(); 48] = [(); size_of::<Registry>()];
impl Registry {
    pub(crate) fn get(&self, instance: Instance) -> Option<Selected> {
        match self.selected.get(&instance).copied() {
            Some(Entry::Primitive(selected)) => Some(selected),
            Some(Entry::Future(_) | Entry::Generator(_) | Entry::Lending(_)) | None => None,
        }
    }
    pub(crate) fn get_future(
        &self,
        instance: Instance,
    ) -> Option<crate::sema::coroutine_methods::FutureMethod> {
        match self.selected.get(&instance).copied() {
            Some(Entry::Future(selected)) => Some(selected),
            Some(Entry::Primitive(_) | Entry::Generator(_) | Entry::Lending(_)) | None => None,
        }
    }
    pub(crate) fn get_generator(
        &self,
        instance: Instance,
    ) -> Option<crate::sema::dispatch::GeneratorMethod> {
        match self.selected.get(&instance).copied() {
            Some(Entry::Generator(selected)) => Some(selected),
            _ => None,
        }
    }
    pub(crate) fn get_lending(
        &self,
        instance: Instance,
    ) -> Option<crate::sema::lending_methods::Method> {
        match self.selected.get(&instance).copied() {
            Some(Entry::Lending(selected)) => Some(selected),
            Some(Entry::Primitive(_) | Entry::Future(_) | Entry::Generator(_)) | None => None,
        }
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }
}
pub(in crate::sema) fn retain(
    facts: &mut Declarations,
    instance: Instance,
    descriptor: Descriptor,
) -> Result<(), &'static str> {
    let selected = Selected {
        instance,
        descriptor,
    };
    selected.validate(facts)?;
    let registry = prepay(facts, instance)?;
    if registry
        .selected
        .get(&instance)
        .is_some_and(|old| match old {
            Entry::Primitive(old) => old.descriptor != descriptor,
            Entry::Future(_) | Entry::Generator(_) | Entry::Lending(_) => true,
        })
    {
        return Err("primitive method instance has conflicting descriptors");
    }
    registry
        .selected
        .insert(instance, Entry::Primitive(selected));
    Ok(())
}

pub(in crate::sema) fn retain_future(
    facts: &mut Declarations,
    selected: crate::sema::coroutine_methods::FutureMethod,
) -> Result<(), &'static str> {
    let instance = selected.instance();
    let registry = prepay(facts, instance)?;
    if registry
        .selected
        .get(&instance)
        .is_some_and(|old| match old {
            Entry::Future(old) => *old != selected,
            Entry::Primitive(_) | Entry::Generator(_) | Entry::Lending(_) => true,
        })
    {
        return Err("future method instance has conflicting actual entry descriptors");
    }
    registry.selected.insert(instance, Entry::Future(selected));
    Ok(())
}

pub(in crate::sema) fn retain_generator(
    facts: &mut Declarations,
    selected: crate::sema::dispatch::GeneratorMethod,
) -> Result<(), &'static str> {
    let instance = selected.instance();
    let registry = prepay(facts, instance)?;
    if registry
        .selected
        .get(&instance)
        .is_some_and(|old| !matches!(old, Entry::Generator(previous) if *previous == selected))
    {
        return Err("generator method instance has conflicting entry descriptors");
    }
    registry
        .selected
        .insert(instance, Entry::Generator(selected));
    Ok(())
}

pub(in crate::sema) fn retain_lending(
    facts: &mut Declarations,
    selected: crate::sema::lending_methods::Method,
) -> Result<(), &'static str> {
    let instance = selected.instance();
    let registry = prepay(facts, instance)?;
    if registry
        .selected
        .get(&instance)
        .is_some_and(|old| match old {
            Entry::Lending(old) => *old != selected,
            Entry::Primitive(_) | Entry::Future(_) | Entry::Generator(_) => true,
        })
    {
        return Err("async method instance has conflicting actual entry descriptors");
    }
    registry.selected.insert(instance, Entry::Lending(selected));
    Ok(())
}

/// A coarse runaway guard on the generated method selections of one session:
/// a whole-graph build compares and polls hundreds of thousands of distinct
/// generated types. The registry's retained bytes are budgeted separately.
const SELECTION_LIMIT: usize = 1 << 24;

fn prepay(facts: &mut Declarations, instance: Instance) -> Result<&mut Registry, &'static str> {
    let registry = facts.primitive_methods.as_deref();
    let (length, capacity, additional, old_work, old_bytes) =
        registry.map_or((0, 0, 1, 0, 0), |registry| {
            (
                registry.selected.len(),
                registry.selected.capacity(),
                usize::from(!registry.selected.contains_key(&instance)),
                registry.work,
                registry.bytes,
            )
        });
    if length.saturating_add(additional) > SELECTION_LIMIT {
        return Err("generated method selection count exceeds its runaway limit");
    }
    let growth =
        crate::support::retained::Growth::map::<Instance, Entry>(length, capacity, additional);
    let work = growth.work.saturating_add(1);
    let bytes = growth.bytes.saturating_add(if registry.is_none() {
        size_of::<Registry>()
    } else {
        0
    });
    let total_work = old_work.saturating_add(work);
    let total_bytes = old_bytes.saturating_add(bytes);
    if let Some(registry) = facts.primitive_methods.as_deref_mut() {
        registry.work = total_work;
        registry.bytes = total_bytes;
    }
    // Saturating cumulative counters remain over-limit after a failed request.
    if total_work > crate::support::crates::MAX_COMPONENTS
        || total_bytes > crate::support::crates::MAX_BYTES
    {
        return Err("generated method registry work/storage budget exceeded");
    }
    if facts.source_bindings.is_some() {
        facts.charge_caller_inputs(work, bytes)?;
    }
    let registry = facts.primitive_methods.get_or_insert_default();
    registry.work = total_work;
    registry.bytes = total_bytes;
    Ok(registry)
}
