use super::super::declarations::generics::{
    Argument, ConstArgument, split_arguments, substitute::Substitute,
};
use super::super::declarations::receivers::{OwnerKind, closed_shape};
use super::super::declarations::traits::{
    Application, Evidence, Goal, GoalOrigin, Implementation, InherentMatch, Outcome, UNSATISFIED,
    constants::{ConstantDispatch, ConstantImpl, ConstantUse},
};
use super::super::store::List;
use super::aggregate_expr::ValueDemand;
use super::methods::LexicalSelection;
use super::{
    Body, Children, Class, DefId, Kind, Missing, NodeId, NodeLink, NonZeroU32, Predicate, Region,
    RegionFact, RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, TypeId, Types, Value,
    constants, resumable,
};
use crate::names::types::FactResult;
use crate::names::types::regions::substitute::Substitution;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Qualifiers {
    pub(super) annotations: Vec<Range<u32>>,
    pub(super) nominal_values: Vec<u32>,
}

struct InherentCapture {
    ty: Term,
    written: ConstantUse,
    selected: ConstantUse,
}

#[derive(Clone, Copy)]
pub(super) enum ConstantContext {
    Expression { reachable: bool },
    Pattern,
}

impl ConstantContext {
    fn reachable(self) -> bool {
        matches!(self, Self::Expression { reachable: true })
    }

    fn region_source(self, site: Site, body: Site, inspect: bool) -> Site {
        match self {
            Self::Pattern if !inspect => body,
            _ => site,
        }
    }
}

#[derive(Default)]
pub(super) struct DeferredConstants {
    entries: Vec<DeferredConstant>,
    sites: super::HashSet<Site>,
}

impl DeferredConstants {
    fn push(&mut self, entry: DeferredConstant) {
        self.sites.insert(entry.site());
        self.entries.push(entry);
    }

    fn contains_site(&self, site: Site) -> bool {
        self.sites.contains(&site)
    }
}

pub(super) enum DeferredConstant {
    Trait {
        site: Site,
        declaration: DefId,
        goal: Goal,
        prefix: Option<Site>,
        explicit: bool,
        term: Term,
        reachable: bool,
    },
    Inherent {
        site: Site,
        def: DefId,
        prefix: Site,
        actual: Term,
        annotation: bool,
        term: Term,
        reachable: bool,
    },
}

impl DeferredConstant {
    fn site(&self) -> Site {
        match *self {
            Self::Trait { site, .. } | Self::Inherent { site, .. } => site,
        }
    }
}

enum InherentCaptureOutcome {
    Resolved(InherentCapture),
    Deferred(Term),
}

impl Body<'_, '_> {
    pub(super) fn inline_constant(
        &mut self,
        site: Site,
        statements: Children,
        tail: Option<NodeId>,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let owner = self.regions.root;
        let parent = self
            .inline_parent
            .or_else(|| self.closure_source())
            .or_else(|| {
                if owner == site {
                    let def = self.initializer?;
                    self.checker.graph.def(def).site
                } else {
                    Some(owner)
                }
            })
            .unwrap_or(owner);
        self.checker
            .typed
            .inline_constants
            .get_or_insert_with(Box::default)
            .insert(
                site,
                constants::InlineSource {
                    parent,
                    owner,
                    repeat: None,
                    reachable,
                },
            );
        let outer = self.inline_parent.replace(site);
        let dependency = (self.retain_dependencies && !self.checker.constants.inspect).then(|| {
            let links = &mut self.checker.typed.links;
            let start = links.len();
            links.push((site, NodeLink::InlineConstant(0)));
            start
        });
        // A direct link inside the block must not deduplicate a later
        // runtime link to the same function, or vice versa.
        let previous_direct = self.last_direct_dependency.take();
        let return_type = self.return_type.take();
        let suspension = std::mem::replace(&mut self.suspension, resumable::Suspension::None);
        let control_start =
            std::mem::replace(&mut self.inline_control_start, self.scratch.controls.len());
        let value = self.block(site, statements, tail, hint, reachable, None);
        if let Some(start) = dependency {
            let links = &mut self.checker.typed.links;
            links[start].1 = NodeLink::InlineConstant(u32::try_from(links.len() - start - 1)?);
        }
        self.last_direct_dependency = previous_direct;
        self.inline_control_start = control_start;
        self.return_type = return_type;
        self.suspension = suspension;
        self.inline_parent = outer;
        value
    }

    pub(super) fn with_constant_qualifier<T>(
        &mut self,
        site: Site,
        resolve: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if !self.const_query {
            return resolve(self);
        }
        let start = u32::try_from(self.scratch.annotations.len())?;
        let nominal_start = u32::try_from(self.scratch.generic_items.len())?;
        let value = resolve(self)?;
        let annotations = start..u32::try_from(self.scratch.annotations.len())?;
        let nominal_values = nominal_start..u32::try_from(self.scratch.generic_items.len())?;
        if (!annotations.is_empty() || !nominal_values.is_empty())
            && self
                .checker
                .typed
                .traits
                .constants
                .as_ref()
                .is_some_and(|constants| constants.contains_use(site))
        {
            let qualifiers = self
                .scratch
                .constant_qualifiers
                .get_or_insert_with(Box::default);
            if !annotations.is_empty() {
                qualifiers.annotations.push(annotations);
            }
            qualifiers.nominal_values.extend(nominal_values);
        }
        Ok(value)
    }

    pub(super) fn primitive_associated_value(
        &mut self,
        site: Site,
        member: Site,
        subject: Term,
    ) -> Result<Option<Value>> {
        let Some((ty, bits)) = self.primitive_constant(member, subject)? else {
            return Ok(None);
        };
        Ok(Some(self.record_primitive_constant(site, ty, bits)?))
    }

    pub(super) fn record_primitive_constant(
        &mut self,
        site: Site,
        ty: TypeId,
        bits: u128,
    ) -> FactResult<Value> {
        self.primitive_scalar(site, ty, bits)?;
        Ok(Value::new(ty))
    }

    pub(super) fn primitive_scalar(
        &mut self,
        site: Site,
        ty: TypeId,
        bits: u128,
    ) -> FactResult<u32> {
        self.checker
            .typed
            .push_primitive_scalar(site, ty, bits.to_ne_bytes())
    }

    pub(super) fn primitive_path_constant(&mut self, site: Site) -> Result<Option<(TypeId, u128)>> {
        if (self.checker.for_lowir || self.checker.inspect_traits)
            && let Some(scalar) = self.checker.direct_primitive_constant(site)?
        {
            return Ok(Some(scalar));
        }
        let Some(&owner) = self.checker.associated_values.get(&site) else {
            return Ok(None);
        };
        let Some(ty) = self.checker.typed.definitions[owner.index()] else {
            return Ok(None);
        };
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments).rev();
        let member = segments.next().ok_or(Missing("path segment"))?;
        let prefix = segments.next().ok_or(Missing("path segment"))?;
        drop(segments);
        let subject = match self.checker.graph.def(owner).kind {
            Kind::SelfType => {
                if self.rejects_const_captures() {
                    self.checker.check_const_self_capture(prefix, owner)?;
                }
                self.checker.check_self_arguments(prefix)?;
                ty.into()
            }
            _ => return Ok(None),
        };
        self.primitive_constant(member, subject)
    }

    pub(super) fn primitive_pattern_constant(
        &mut self,
        site: Site,
        qualifier: Option<Term>,
    ) -> Result<Option<(TypeId, u128)>> {
        match self.checker.syntax(site) {
            Syntax::Path(..) => {
                if let Some(value) = self.primitive_path_constant(site)? {
                    return Ok(Some(value));
                }
                if let Some(&owner) = self.checker.associated_values.get(&site)
                    && self.checker.graph.def(owner).kind == Kind::Alias
                {
                    let Syntax::Path(_, segments) = self.checker.syntax(site) else {
                        unreachable!()
                    };
                    let member = self
                        .checker
                        .children(site, segments)
                        .next_back()
                        .ok_or(Missing("syntax child"))?;
                    let subject = self.alias_value(site, owner, true)?;
                    return self.primitive_constant(member, subject);
                }
            }
            Syntax::Qualified(subject, None, member) => {
                let subject = match qualifier {
                    Some(ty) => ty,
                    None => self.annotation(site.child(subject))?,
                };
                return self.primitive_constant(site.child(member), subject);
            }
            _ => {}
        }
        Ok(None)
    }

    fn primitive_constant(
        &mut self,
        member: Site,
        subject: Term,
    ) -> Result<Option<(TypeId, u128)>> {
        if !(self.checker.for_lowir || self.checker.inspect_traits) {
            return Ok(None);
        }
        let (subject, shape) = self.shape(subject);
        let name = self
            .method_name(member)
            .map(|name| self.checker.graph.names.get(name));
        let (Some(Shape::Primitive(primitive)), Some(name)) = (shape, name) else {
            return Ok(None);
        };
        let Some(bits) = super::super::patterns::ranks::scalar_limit(primitive, name) else {
            return Ok(None);
        };
        self.checker
            .check_primitive_constant_feature(member, primitive)?;
        let leaf = match self.checker.syntax(member) {
            Syntax::Path(_, segments) => self
                .checker
                .children(member, segments)
                .next_back()
                .ok_or(Missing("syntax child"))?,
            _ => member,
        };
        let (regions, arguments) = split_arguments(self.checker, leaf)?;
        if !regions.is_empty() || !arguments.is_empty() {
            return Err(self.checker.error(
                member,
                "primitive constants do not accept generic arguments",
            ));
        }
        Ok(Some((subject.resolved_type()?, bits)))
    }

    pub(super) fn associated_initializer(&self) -> bool {
        self.initializer
            .is_some_and(|def| self.checker.typed.traits.constant_owner(def).is_some())
    }

    pub(super) fn publish_pattern_selections(&mut self) -> FactResult<()> {
        if let Some(sites) = self.scratch.pattern_selections.get_mut()
            && !sites.is_empty()
        {
            self.checker
                .typed
                .traits
                .constants_mut()?
                .record_pattern_selections(
                    &self.regions,
                    self.scratch.trait_work.universal_count,
                    std::mem::take(&mut self.scratch.trait_work.assumptions),
                    sites.drain(..),
                )?;
        }
        Ok(())
    }

    pub(super) fn pattern_constant(
        &mut self,
        site: Site,
        input: Term,
    ) -> Result<Option<(DefId, TypeId)>> {
        if self.checker.typed.traits.constants.is_some()
            || self.checker.graph.imports_primitive_members()
        {
            let selected = match self.checker.syntax(site) {
                Syntax::Path(..) => {
                    self.associated_constant_path(site, Some(input), ConstantContext::Pattern)?
                }
                Syntax::Qualified(subject, Some(trait_path), member) => self
                    .qualified_trait_constant(
                        site,
                        site.child(subject),
                        site.child(trait_path),
                        site.child(member),
                        ConstantContext::Pattern,
                    )?,
                Syntax::Qualified(subject, None, member)
                    if self
                        .method_name(site.child(member))
                        .is_some_and(|name| self.has_associated_constant_name(name, true)) =>
                {
                    let prefix = site.child(subject);
                    self.with_constant_qualifier(site, |body| {
                        let ty = body.annotation(prefix)?;
                        body.constant_with_prefix(
                            site,
                            prefix,
                            site.child(member),
                            ty,
                            (true, ConstantContext::Pattern, Some(input)),
                        )
                    })?
                }
                _ => None,
            };
            if let Some(selected) = selected {
                self.record(site, selected.term, None, None);
                return Ok(Some((
                    self.checker.references[&site],
                    selected.term.resolved_type()?,
                )));
            }
        }
        if let Some(&def) = self.checker.references.get(&site)
            && self.checker.graph.def(def).kind == Kind::Const
        {
            return Ok(Some((def, self.checker.typed.definition_type(def)?)));
        }
        Ok(None)
    }

    pub(super) fn qualified_trait_constant(
        &mut self,
        site: Site,
        subject: Site,
        path: Site,
        member: Site,
        context: ConstantContext,
    ) -> Result<Option<Value>> {
        let Some((definition, declaration)) = self
            .checker
            .typed
            .traits
            .constants
            .as_ref()
            .and_then(|constants| {
                let definition = self.checker.resolved_type(path)?;
                Some((
                    definition,
                    constants.declaration(definition, self.method_name(member)?)?,
                ))
            })
        else {
            return Ok(None);
        };
        self.check_constant_member_arguments(member)?;
        self.with_constant_qualifier(site, |body| {
            let ty = body.annotation(subject)?;
            let arguments = split_arguments(body.checker, path)?;
            // Like a qualified method, the value path infers omitted lifetimes.
            let goal = body.written_trait_goal(
                path,
                ty,
                definition,
                arguments,
                (RegionOrigin::Annotation, true),
            )?;
            body.trait_constant_value(
                site,
                declaration,
                goal,
                (Some(subject), true, false),
                context,
            )
            .map(Some)
        })
    }

    pub(super) fn associated_constant_path(
        &mut self,
        site: Site,
        hint: Option<Term>,
        context: ConstantContext,
    ) -> Result<Option<Value>> {
        self.with_constant_qualifier(site, |body| body.lookup_constant_path(site, hint, context))
    }

    fn has_associated_constant_name(
        &self,
        name: crate::names::NameId,
        possibly_primitive: bool,
    ) -> bool {
        self.checker
            .typed
            .traits
            .constants
            .as_ref()
            .is_some_and(|constants| constants.has_name(name))
            || possibly_primitive && self.checker.graph.has_primitive_member_name(name)
    }

    fn demand_primitive_constant_member(
        &mut self,
        site: Site,
        subject: Term,
        name: crate::names::NameId,
    ) -> Result<()> {
        if let Some(Shape::Primitive(primitive)) = self.shape(subject).1
            && let Some(head) = self.checker.graph.primitive_definition(primitive.ordinal())
        {
            self.checker.demand_primitive_member(site, head, name)?;
        }
        Ok(())
    }

    fn lookup_constant_path(
        &mut self,
        site: Site,
        hint: Option<Term>,
        context: ConstantContext,
    ) -> Result<Option<Value>> {
        if self.checker.typed.traits.constants.is_none()
            && !self.checker.graph.imports_primitive_members()
        {
            return Ok(None);
        }
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let resolved = self.checker.references.get(&site).copied();
        let direct =
            resolved.filter(|&def| self.checker.typed.traits.constant_owner(def).is_some());
        let owner = self.checker.associated_values.get(&site).copied();
        if owner.is_none()
            && direct.is_none()
            && resolved.is_none_or(|def| self.checker.graph.def(def).kind != Kind::Function)
        {
            return Ok(None);
        }
        let mut segments = self.checker.children(site, segments).rev();
        let (Some(member), Some(prefix)) = (segments.next(), segments.next()) else {
            return Ok(None);
        };
        let Some(name) = self.method_name(member) else {
            return Ok(None);
        };
        // A primitive member with this spelling cannot require loading a
        // constant for a struct or enum. Leave its qualifier to method lookup.
        let possibly_primitive = owner.is_none_or(|owner| {
            !matches!(
                self.checker.graph.def(owner).kind,
                Kind::Struct | Kind::Enum
            )
        });
        if !self.has_associated_constant_name(name, possibly_primitive) {
            return Ok(None);
        }
        self.check_associated_qualifiers(segments)?;
        if direct.is_none() && owner.is_none() {
            // Self::NAME can resolve lexically to a trait impl method.
            // A value path must first consider the inherent constant.
            if self
                .method_name(prefix)
                .is_none_or(|name| self.checker.graph.names.get(name) != "Self")
            {
                return Ok(None);
            }
            let Some(owner) =
                resolved.and_then(|def| self.checker.typed.associated.trait_impl_method_owner(def))
            else {
                return Ok(None);
            };
            let subject = self.checker.typed.definition_type(owner)?;
            let value = self.inherent_impl_constant(site, prefix, subject, name, context)?;
            if value.is_some() {
                if self.rejects_const_captures() {
                    self.checker.check_const_self_capture(prefix, owner)?;
                }
                self.checker.check_self_arguments(prefix)?;
                self.check_constant_member_arguments(member)?;
            }
            return Ok(value);
        }
        if let Some(def) = direct
            && let Some(origin) = self.checker.typed.traits.constant_owner(def)
        {
            let self_prefix = self
                .method_name(prefix)
                .is_some_and(|name| self.checker.graph.names.get(name) == "Self");
            if self_prefix && self.rejects_const_captures() {
                self.checker
                    .check_const_self_capture(prefix, origin.self_def)?;
            }
            match origin.kind {
                OwnerKind::Trait(definition) => {
                    self.check_constant_member_arguments(member)?;
                    let identity = self.checker.typed.traits.identities[&definition];
                    if self_prefix {
                        self.checker.check_self_arguments(prefix)?;
                        let goal = Goal::from_application(&self.checker.typed.types, identity);
                        return self
                            .trait_constant_value(
                                site,
                                def,
                                goal,
                                (Some(prefix), false, false),
                                context,
                            )
                            .map(Some);
                    }
                    // A result of Self is an ordinary type-inference equation.
                    let subject = hint
                        .filter(|_| {
                            self.checker.typed.definitions[def.index()] == Some(identity.subject)
                        })
                        .unwrap_or_else(|| self.scratch.terms.variable(Class::Any));
                    let (lifetimes, explicit) = split_arguments(self.checker, prefix)?;
                    let goal =
                        self.inferred_trait_goal(site, definition, subject, &lifetimes, &explicit)?;
                    return self
                        .trait_constant_value(site, def, goal, (None, true, false), context)
                        .map(Some);
                }
                OwnerKind::TraitImpl(definition) if self_prefix => {
                    self.checker.check_self_arguments(prefix)?;
                    if let Some(subject) = self.checker.typed.definitions[origin.self_def.index()]
                        && let Some((ty, bits)) = self.primitive_constant(member, subject.into())?
                    {
                        if matches!(context, ConstantContext::Pattern) {
                            return Ok(None);
                        }
                        return Ok(Some(self.record_primitive_constant(site, ty, bits)?));
                    }
                    self.check_constant_member_arguments(member)?;
                    let declaration = self
                        .checker
                        .typed
                        .traits
                        .constants()?
                        .declaration(definition, name)
                        .ok_or_else(|| self.checker.error(site, UNSATISFIED))?;
                    return self
                        .impl_self_constant(site, prefix, origin.self_def, declaration, context)
                        .map(Some);
                }
                OwnerKind::Inherent if owner.is_none() => {
                    let target = self.checker.typed.definition_type(origin.self_def)?;
                    let subject = if self_prefix {
                        self.checker.check_self_arguments(prefix)?;
                        target.into()
                    } else {
                        let Shape::Aggregate(nominal, ..) = self.checker.typed.types.get(target)
                        else {
                            unreachable!()
                        };
                        let template = self.checker.typed.definition_type(nominal)?;
                        self.nominal_value_at(prefix, template, site)?
                    };
                    return self.constant_with_prefix(
                        site,
                        prefix,
                        member,
                        subject,
                        (false, context, hint),
                    );
                }
                _ => {}
            }
        }
        let Some(owner) = owner else { return Ok(None) };
        let Some(default) = self.checker.typed.definitions[owner.index()] else {
            return Ok(None);
        };
        let subject = match self.checker.graph.def(owner).kind {
            Kind::Alias => self.alias_value(site, owner, true)?,
            Kind::Struct | Kind::Enum
                if matches!(self.checker.syntax(prefix), Syntax::Applied(..))
                    || self.checker.parameterized(owner)
                    || self.checker.typed.types.has_regions(default) =>
            {
                self.nominal_application(
                    prefix,
                    default,
                    site,
                    super::generics::NominalValue::Constant(name),
                )?
            }
            Kind::SelfType => {
                if self.rejects_const_captures() {
                    self.checker.check_const_self_capture(prefix, owner)?;
                }
                self.checker.check_self_arguments(prefix)?;
                default.into()
            }
            _ => default.into(),
        };
        self.constant_with_prefix(site, prefix, member, subject, (false, context, hint))
    }

    fn impl_self_constant(
        &mut self,
        site: Site,
        prefix: Site,
        owner: DefId,
        declaration: DefId,
        context: ConstantContext,
    ) -> Result<Value> {
        let Some(implementation) = self.checker.typed.traits.constant_impl(owner) else {
            return Err(self
                .checker
                .error(site, "cycle in implementation header dependencies"));
        };
        let subject = implementation.application.subject;
        let name = self.checker.graph.def(declaration).name;
        if let Some(value) = self.inherent_impl_constant(site, prefix, subject, name, context)? {
            return Ok(value);
        }
        let goal = Goal::from_application(&self.checker.typed.types, implementation.application);
        self.trait_constant_value(
            site,
            declaration,
            goal,
            (Some(prefix), false, false),
            context,
        )
    }

    fn inherent_impl_constant(
        &mut self,
        site: Site,
        prefix: Site,
        subject: TypeId,
        name: crate::names::NameId,
        context: ConstantContext,
    ) -> Result<Option<Value>> {
        self.demand_primitive_constant_member(site, subject.into(), name)?;
        if let (Some(member), _) =
            self.pick_inherent_constant(site, name, subject.into(), Some(subject), false)?
            && self
                .checker
                .graph
                .allows(self.checker.graph.def(member).access, self.module)
            && self
                .checker
                .graph
                .unavailable_library_feature(member, site, None)
                .is_none()
        {
            return self
                .inherent_constant_value(
                    site,
                    member,
                    prefix,
                    subject.into(),
                    (false, context, None, false),
                )
                .map(Some);
        }
        Ok(None)
    }

    pub(super) fn constant_with_prefix(
        &mut self,
        site: Site,
        prefix: Site,
        member: Site,
        subject: Term,
        (annotation, context, hint): (bool, ConstantContext, Option<Term>),
    ) -> Result<Option<Value>> {
        let Some(name) = self.method_name(member) else {
            return Ok(None);
        };
        if !self.checker.graph.imports_primitive_members()
            && let Some((ty, bits)) = self.primitive_constant(member, subject)?
        {
            return match context {
                ConstantContext::Pattern => Ok(None),
                ConstantContext::Expression { .. } => {
                    Ok(Some(self.record_primitive_constant(site, ty, bits)?))
                }
            };
        }
        self.demand_primitive_constant_member(site, subject, name)?;
        if !self
            .checker
            .typed
            .traits
            .constants
            .as_ref()
            .is_some_and(|constants| constants.has_name(name))
        {
            return Ok(None);
        }
        let open = self.early_constant_owner(subject);
        let known = if open {
            None
        } else {
            self.known_constant_subject(site, subject)?
        };
        let (inherent, failure) = self.pick_inherent_constant(site, name, subject, known, open)?;
        if let Some(def) = inherent
            && self
                .checker
                .graph
                .allows(self.checker.graph.def(def).access, self.module)
            && self
                .checker
                .graph
                .unavailable_library_feature(def, site, None)
                .is_none()
        {
            self.check_constant_member_arguments(member)?;
            let result_hint = hint.filter(|_| known.is_none() && !open);
            return self
                .inherent_constant_value(
                    site,
                    def,
                    prefix,
                    subject,
                    (annotation, context, result_hint, false),
                )
                .map(Some);
        }
        let known = if open {
            self.known_constant_subject(site, subject)?
        } else {
            known
        };
        self.prepare_trait_assumptions()?;
        if let Some(known) = known {
            let visible = self.projected_method_traits(site, known, name)?;
            let mut choice = None;
            for &application in self.scratch.trait_work.assumptions.for_subject(known) {
                if visible.is_none_or(|list| {
                    self.checker
                        .trait_visibility
                        .get(list)
                        .binary_search(&application.definition)
                        .is_ok()
                }) && let Some(declaration) = self
                    .checker
                    .typed
                    .traits
                    .constants()?
                    .declaration(application.definition, name)
                    && choice.replace((declaration, application)).is_some()
                {
                    return Err(self
                        .checker
                        .error(site, "multiple applicable trait methods"));
                }
            }
            if let Some((declaration, application)) = choice {
                self.check_constant_member_arguments(member)?;
                let goal = Goal::from_application(&self.checker.typed.types, application);
                return self
                    .trait_constant_value(
                        site,
                        declaration,
                        goal,
                        (Some(prefix), false, false),
                        context,
                    )
                    .map(Some);
            }
        }
        let early = self.checker.prepare_early_constant_visibility();
        let track_header_demands = early && self.const_query && self.inspects_closed_constant();
        let candidates = self.checker.trait_visibility.candidates(
            self.checker.graph,
            &self.checker.typed.traits,
            site,
            name,
        )?;
        let mut choice = None;
        for index in 0..self.checker.trait_visibility.get(candidates).len() {
            let definition = self.checker.trait_visibility.get(candidates)[index];
            let Some(declaration) = self
                .checker
                .typed
                .traits
                .constants()?
                .declaration(definition, name)
            else {
                continue;
            };
            let before =
                track_header_demands.then(|| self.checker.const_argument_header_revision());
            if early && let Some(known) = known {
                self.checker
                    .require_early_trait_for_subject(site, definition, known)?;
            }
            if let Some(candidate) =
                self.lexical_implementation(site, subject, definition, declaration)?
            {
                let resumed = before
                    .is_some_and(|before| before != self.checker.const_argument_header_revision());
                if choice.replace((candidate, resumed)).is_some() {
                    return Err(self
                        .checker
                        .error(site, "multiple applicable trait methods"));
                }
            }
        }
        let Some((choice, resumed)) = choice else {
            if let Some(def) = inherent {
                if !self
                    .checker
                    .graph
                    .allows(self.checker.graph.def(def).access, self.module)
                {
                    return Err(self.checker.error(site, "inherent method is private"));
                }
                self.check_method_access(site, def)?;
            }
            if early && candidates != List::EMPTY {
                return Err(self
                    .checker
                    .error(site, "no applicable trait method for this prefix"));
            }
            if let Some(message) = failure.diagnostic() {
                return Err(self.checker.error(site, message));
            }
            if self.const_query && matches!(failure, InherentMatch::Unsatisfied(_)) {
                return Err(self.checker.error(site, UNSATISFIED));
            }
            return Ok(None);
        };
        self.check_constant_member_arguments(member)?;
        let (declaration, mut goal) = match choice {
            LexicalSelection::Exact(selection) => (
                selection.declaration,
                Goal::from_application(&self.checker.typed.types, selection.goal),
            ),
            LexicalSelection::Inferred {
                declaration,
                definition,
                subject,
                ..
            } => (
                declaration,
                self.inferred_trait_goal(site, definition, subject, &[], &[])?,
            ),
        };
        if self.initializer.is_none()
            && !self.const_query
            && matches!(context, ConstantContext::Expression { .. })
        {
            goal.subject = self.shorthand_constant_receiver(site, &goal);
        }
        self.trait_constant_value(
            site,
            declaration,
            goal,
            (Some(prefix), false, resumed),
            context,
        )
        .map(Some)
    }

    fn trait_constant_value(
        &mut self,
        site: Site,
        declaration: DefId,
        mut goal: Goal,
        (prefix, explicit, resumed): (Option<Site>, bool, bool),
        context: ConstantContext,
    ) -> Result<Value> {
        self.check_method_access(site, declaration)?;
        let inspect_pattern =
            self.checker.inspect_traits && matches!(context, ConstantContext::Pattern);
        let written_subject = inspect_pattern
            .then(|| self.scratch.terms.root(goal.subject).concrete())
            .flatten();
        goal.subject = self.pattern_constant_subject(site, goal.subject, context, true);
        goal.origin = Some(match (self.const_query, context) {
            (true, _) => GoalOrigin::EarlyConstant,
            (_, ConstantContext::Pattern) => GoalOrigin::PatternConstant,
            _ => GoalOrigin::Dispatch {
                scoped_result: false,
            },
        });
        let inspect_value = self.inspects_closed_constant();
        let early_type = if inspect_value {
            self.early_trait_constant_type(site, declaration, &goal)?
        } else {
            None
        };
        let referent = early_type.and_then(|(_, ty)| match self.checker.typed.types.get(ty) {
            Shape::Reference(_, _, referent)
                if matches!(self.const_value_demand, Some(ValueDemand::FieldBase(source)) if source == site) => Some(referent),
            _ => None,
        });
        let (outcome, opened) = self.prove_constant_trait(
            site,
            &goal,
            (declaration, referent),
            (inspect_value, resumed),
        )?;
        let mut evidence = match outcome {
            Outcome::Proven(evidence) => evidence,
            Outcome::Deferred => {
                return self.defer_or_reject_constant(
                    site,
                    declaration,
                    goal,
                    (prefix, explicit, resumed),
                    context,
                );
            }
            _ => return Err(self.checker.error(site, UNSATISFIED)),
        };
        let application = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|err| self.checker.error(site, err.message()))?
            .ok_or_else(|| self.checker.error(site, UNSATISFIED))?;
        // The declared trait inputs have their own bounds in the caller's
        // scope, in addition to the selected impl's independently opened bounds.
        for predicate in self.checker.constant_argument_outlives(site, application)? {
            self.require_predicate(site, predicate);
        }
        // A rigid, region-free pattern application can independently supply
        // its value. The original caller proof remains attached to this site.
        if matches!(context, ConstantContext::Pattern)
            && matches!(evidence, Evidence::Assumed(_))
            && !application.has_regions(&self.checker.typed.types)
            && self.checker.closed_trait(application)
            && let Outcome::Proven(selected @ Evidence::Implemented { .. }) =
                self.prove_closed_pattern_trait(site, &goal)?
        {
            evidence = selected;
        }
        let use_ =
            ConstantUse::from_application(&mut self.checker.typed.types, declaration, application);
        let (selected, owner, bound) = self.select_trait_constant(site, use_, evidence)?;
        let template = self
            .checker
            .require_associated_constant_type(declaration, site)?;
        let projected = self.checker.typed.types.contains_projection(template);
        let type_application = match evidence {
            // The proof relates the written lifetimes to this assumption.
            // Its associated equations use the assumption's exact slots.
            Evidence::Assumed(assumed) if projected => assumed,
            _ => application,
        };
        let ty = if let Some((_, ty)) = early_type.filter(|&(inputs, _)| inputs == type_application)
        {
            ty
        } else {
            self.checker.apply_trait_constant_type(
                site,
                template,
                type_application,
                owner.map(|implementation| {
                    (
                        implementation.owner,
                        Some((implementation.arguments, implementation.lifetimes)),
                    )
                }),
            )?
        };
        let parent = (self.const_query && self.checker.inspect_traits).then_some(type_application);
        let ty = self.normalize_body_requirement(site, ty, parent)?;
        if let Some(receiver) = opened.receiver
            && let Evidence::Implemented { implementation, .. } = evidence
        {
            self.retain_inferred_constant_scope(
                self.regions.root,
                implementation,
                receiver,
                Some(ty),
            )?;
        }
        if self.const_query
            && self.checker.for_lowir
            && self.initializer.is_none()
            && !self.const_argument.needs_substitution
        {
            let typed = &self.checker.typed;
            // A selected callable result can require substitution even
            // when its final function pointer contains no regions.
            self.const_argument.needs_substitution = application.has_regions(&typed.types)
                || matches!(typed.types.get(ty), Shape::Function { .. })
                    && owner.is_some_and(|implementation| implementation.arguments != List::EMPTY)
                    && typed.definitions[declaration.index()]
                        .is_some_and(|template| typed.types.contains_projection(template));
        }
        // A projected callable's declaration and nested result proofs fix
        // the type of this expression. Check the initializer's override when
        // evaluation demands it, after the enclosing expression has a type.
        let deferred_override =
            projected && matches!(self.checker.typed.types.get(ty), Shape::Function { .. });
        if opened.declared_result
            && matches!(self.checker.typed.types.get(ty), Shape::Aggregate(..))
        {
            self.checker.prepare_const_value_fields(ty)?;
        }
        if let Some(referent) = opened.referent {
            self.checker.require_const_type_properties(referent)?;
        }
        let value_scope =
            if inspect_value && let Evidence::Implemented { implementation, .. } = evidence {
                self.checker.retain_constant_value_header(
                    site,
                    type_application,
                    implementation,
                    &self.regions,
                )?
            } else {
                None
            };
        if self.const_query
            && !deferred_override
            && let (Some(selected), Some(owner)) = (selected, owner)
        {
            self.checker.check_early_constant_override(
                declaration,
                selected.declaration,
                owner.owner,
                value_scope
                    .filter(|_| opened.selection != List::EMPTY)
                    .map(|base| (opened.selection, base)),
            )?;
            if opened.declared_result {
                self.checker.retain_scoped_constant_initializer(
                    site,
                    selected.declaration,
                    owner.owner,
                    opened.selection,
                )?;
            }
            if let Some(referent) = opened.referent {
                self.checker
                    .mark_scoped_constant_initializer(selected.declaration)?;
                self.checker.publish_const_referent_constructors(referent)?;
            }
            if opened.follows_initializer {
                self.checker
                    .retain_const_argument_after_initializer(selected.declaration);
            }
        }
        if let Some(receiver) = opened.receiver
            && let Evidence::Implemented { implementation, .. } = evidence
        {
            self.retain_inferred_constant_scope(site, implementation, receiver, None)?;
        }
        self.form_early_constant_result(site, ty, selected.map(|member| member.declaration))?;
        if self.checker.inspect_traits
            && !self.const_query
            && let Shape::Aggregate(owner, nominal, regions, arguments) =
                self.checker.typed.types.get(ty)
            && arguments != List::EMPTY
            && self
                .checker
                .covariant_projected_tuple(owner, nominal, regions)
        {
            // The selected member supplies the value. Its applied result
            // also has its own nominal contract at this occurrence.
            self.prove_early_constant_result(site, ty)?;
        }
        let dispatch = selected.map(|selected| ConstantDispatch {
            selected: if selected.declaration == declaration {
                use_
            } else {
                selected
            },
            implementation: owner,
        });
        if inspect_pattern
            && self.scratch.trait_work.universal_count != 0
            && let Some(owner) = owner
            && owner.lifetimes != List::EMPTY
        {
            let opened = written_subject.is_some_and(|written| written != application.subject)
                || self.has_written_callable_lifetimes(application.lifetimes);
            if opened
                || application
                    .uses_outer_lifetimes(&self.checker.typed, &mut self.scratch.region_types)
            {
                let replay_subject =
                    opened.then_some(written_subject.unwrap_or(application.subject));
                self.scratch
                    .pattern_selections
                    .ensure()
                    .push((site, replay_subject));
            }
        }
        if self.checker.inspect_traits {
            self.checker.typed.traits.paths.push((
                site,
                declaration,
                goal.definition,
                prefix,
                explicit,
                bound,
            ));
        }
        let evaluation = self.associated_evaluation_use(use_, evidence);
        self.record_associated_constant(site, (use_, evaluation), dispatch, context)?;
        Ok(Value::new(ty))
    }

    fn associated_evaluation_use(
        &mut self,
        written: ConstantUse,
        evidence: Evidence,
    ) -> ConstantUse {
        if let Evidence::Assumed(assumption) = evidence
            && (self.associated_initializer() || self.inline_parent.is_some())
        {
            // The lookup application may contain proof-local witnesses.
            // Replay uses the exact premise in the enclosing declaration.
            ConstantUse::from_application(
                &mut self.checker.typed.types,
                written.declaration,
                assumption,
            )
        } else {
            written
        }
    }

    fn select_trait_constant(
        &self,
        site: Site,
        use_: ConstantUse,
        evidence: Evidence,
    ) -> Result<(Option<ConstantUse>, Option<ConstantImpl>, bool)> {
        Ok(match evidence {
            Evidence::Assumed(_) => (None, None, true),
            Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            } => {
                let selected = self
                    .checker
                    .typed
                    .traits
                    .constants()?
                    .selected(implementation.owner, use_.declaration)
                    .ok_or_else(|| self.checker.error(site, UNSATISFIED))?;
                (
                    Some(ConstantUse {
                        declaration: selected,
                        arguments,
                        lifetimes,
                    }),
                    Some(ConstantImpl {
                        owner: implementation.owner,
                        arguments,
                        lifetimes,
                        trait_arguments: use_.arguments,
                        trait_lifetimes: use_.lifetimes,
                    }),
                    false,
                )
            }
            Evidence::Builtin
                if self
                    .checker
                    .graph
                    .role(crate::names::source_bindings::Role::FieldOffset)
                    == Some(use_.declaration) =>
            {
                (Some(use_), None, false)
            }
            Evidence::Builtin | Evidence::BuiltinOperator(_) | Evidence::BuiltinIterator { .. } => {
                return Err(self.checker.error(site, UNSATISFIED));
            }
        })
    }

    fn defer_or_reject_constant(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: Goal,
        (prefix, explicit, resumed): (Option<Site>, bool, bool),
        context: ConstantContext,
    ) -> Result<Value> {
        if let Some(term) =
            self.deferred_constant_term(site, declaration, &goal, resumed, context)?
        {
            return Ok(self.defer_constant(
                site,
                declaration,
                goal,
                (prefix, explicit),
                term,
                context.reachable(),
            ));
        }
        if self.const_query {
            let ty = self
                .checker
                .require_associated_constant_type(declaration, site)?;
            let message = if self.checker.typed.types.contains_projection(ty) {
                "associated type projection requires normalization"
            } else {
                UNSATISFIED
            };
            return Err(self.checker.error(site, message));
        }
        Err(self.checker.error(site, UNSATISFIED))
    }

    fn deferred_constant_term(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: &Goal,
        resumed: bool,
        context: ConstantContext,
    ) -> Result<Option<Term>> {
        // Defer an associated constant whose trait inputs still contain
        // inference holes when its declared type can be instantiated directly.
        if resumed || self.const_query || !matches!(context, ConstantContext::Expression { .. }) {
            return Ok(None);
        }
        let open = self
            .scratch
            .terms
            .find_root(goal.subject)
            .concrete()
            .is_none()
            || goal.arguments.iter().any(|&arg| match arg {
                Argument::Type(ty) => self.scratch.terms.find_root(ty).concrete().is_none(),
                Argument::Const(value) => {
                    matches!(
                        self.scratch.terms.const_root(value),
                        ConstArgument::Infer(_)
                    )
                }
            });
        if !open {
            return Ok(None);
        }
        let Some(&schema) = self.checker.typed.traits.schemas.get(&goal.definition) else {
            return Ok(None);
        };
        let template = self
            .checker
            .require_associated_constant_type(declaration, site)?;
        let types = &self.checker.typed.types;
        if types.contains_projection(template) {
            return Ok(None);
        }
        let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
        if types.has_regions(template) && lifetimes.len() != schema.lifetimes as usize {
            return Ok(None);
        }
        let mut substitute = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |def| {
                if def == schema.self_def {
                    Some(Argument::Type(goal.subject))
                } else {
                    self.checker
                        .generics
                        .argument(goal.definition, &goal.arguments, def)
                }
            },
        );
        if !lifetimes.is_empty() {
            substitute = substitute.with_region_arguments(&lifetimes);
        }
        substitute
            .apply_reusing(template, &mut self.scratch.call_substitution)
            .map(Some)
    }

    fn defer_constant(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: Goal,
        (prefix, explicit): (Option<Site>, bool),
        term: Term,
        reachable: bool,
    ) -> Value {
        self.scratch
            .deferred_constants
            .ensure()
            .push(DeferredConstant::Trait {
                site,
                declaration,
                goal,
                prefix,
                explicit,
                term,
                reachable,
            });
        Value::new(term)
    }

    pub(super) fn has_deferred_constant(&self, site: Site) -> bool {
        self.scratch
            .deferred_constants
            .get()
            .is_some_and(|pending| pending.contains_site(site))
    }

    pub(super) fn finish_deferred_constants(&mut self) -> Result<()> {
        if let Some(mut pending) = self.scratch.deferred_constants.take() {
            pending.sites.clear();
            for entry in pending.entries.drain(..) {
                match entry {
                    DeferredConstant::Trait {
                        site,
                        declaration,
                        goal,
                        prefix,
                        explicit,
                        term,
                        reachable,
                    } => {
                        let value = self.trait_constant_value(
                            site,
                            declaration,
                            goal,
                            (prefix, explicit, true),
                            ConstantContext::Expression { reachable },
                        )?;
                        self.unify(value.term, term, site)?;
                    }
                    DeferredConstant::Inherent {
                        site,
                        def,
                        prefix,
                        actual,
                        annotation,
                        term,
                        reachable,
                    } => {
                        let value = self.inherent_constant_value(
                            site,
                            def,
                            prefix,
                            actual,
                            (
                                annotation,
                                ConstantContext::Expression { reachable },
                                Some(term),
                                true,
                            ),
                        )?;
                        self.unify(value.term, term, site)?;
                    }
                }
            }
            self.scratch.deferred_constants.restore(pending);
        }
        Ok(())
    }

    fn retain_inferred_constant_scope(
        &mut self,
        source: Site,
        implementation: Implementation,
        (first, end): (NonZeroU32, NonZeroU32),
        result: Option<TypeId>,
    ) -> FactResult<()> {
        let mut lifetimes = std::mem::take(&mut self.scratch.call_binders);
        lifetimes.clear();
        for slot in first.get()..end.get() {
            let opened = self.region_var(source, RegionOrigin::Inference);
            let written = Region::Pending(
                NonZeroU32::new(slot).ok_or(Missing("representable nonzero slot"))?,
            );
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                written,
                opened,
            ));
            lifetimes.push(opened);
        }
        let substitute = &mut self.scratch.substitutions;
        let types = &mut self.checker.typed.types;
        substitute.reset();
        let env = Substitution {
            arguments: &lifetimes,
            captures: &[],
            remove_binder: false,
        };
        substitute.apply(types, implementation.application.subject, 0, &env);
        if let Some(result) = result {
            substitute.reset();
            substitute.rewrite(types, result, 0, &|region, _| match region {
                Region::Pending(id) if (first..end).contains(&id) => {
                    lifetimes[(id.get() - first.get()) as usize]
                }
                _ => region,
            });
        }
        self.scratch.call_binders = lifetimes;
        Ok(())
    }

    fn early_trait_constant_type(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: &Goal,
    ) -> Result<Option<(Application, TypeId)>> {
        let types = &self.checker.typed.types;
        if !goal
            .subject
            .concrete()
            .is_some_and(|ty| types.has_regions(ty))
        {
            return Ok(None);
        }
        if self.checker.typed.definitions[declaration.index()]
            .is_some_and(|ty| !types.has_regions(ty) && !types.has_parameters(ty))
        {
            return Ok(None);
        }
        let Some(goal) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|error| self.checker.error(site, error.message()))?
            .filter(|&goal| self.checker.closed_trait(goal))
        else {
            return Ok(None);
        };
        // An unprojected declaration type is available independently of the
        // implementation. The selected value still has to prove its parent.
        let template = self
            .checker
            .require_associated_constant_type(declaration, site)?;
        if self.checker.typed.types.contains_projection(template) {
            return Ok(None);
        }
        let storage = match self.checker.typed.types.get(template) {
            Shape::Aggregate(_, index, ..)
                if !self.checker.status.aggregate_properties_ready
                    && !matches!(self.const_value_demand, Some(ValueDemand::Discarded { operand, .. }) if operand == site) =>
            {
                Some(index)
            }
            _ => None,
        };
        if let Some(index) = storage {
            self.checker.require_nominal_fields(index, site)?;
        }
        let result = self
            .checker
            .apply_trait_constant_type(site, template, goal, None)?;
        if storage.is_some() {
            self.checker.prepare_const_value_fields(result)?;
            self.checker.require_const_type_properties(result)?;
        }
        Ok(Some((goal, result)))
    }

    fn inspects_closed_constant(&self) -> bool {
        self.checker.inspect_traits
            && ((self.const_query && self.initializer.is_none())
                || self.const_argument.in_discriminant)
    }

    fn inherent_constant_value(
        &mut self,
        site: Site,
        def: DefId,
        prefix: Site,
        actual: Term,
        (annotation, context, hint, resumed): (bool, ConstantContext, Option<Term>, bool),
    ) -> Result<Value> {
        if !self
            .checker
            .graph
            .allows(self.checker.graph.def(def).access, self.module)
        {
            return Err(self.checker.error(site, "inherent method is private"));
        }
        if let Some((at, message)) = self.checker.graph.unavailable_library_item(def, site, None) {
            return Err(self.checker.error_at(site, at, message));
        }
        let owner = self
            .checker
            .typed
            .traits
            .constant_owner(def)
            .ok_or(Missing("owner of an associated constant"))?;
        let owner_def = owner.self_def;
        let template = self.checker.require_associated_constant_type(def, site)?;
        // A constant of type Self can infer omitted owner arguments from
        // its result. Select the member before applying this equation.
        if let Some(expected) = hint
            && self.checker.typed.definitions[owner_def.index()] == Some(template)
        {
            self.relate(actual, expected, Relation::TraitEqual, site)?;
        }
        let capture = match self.inherent_constant_capture(
            site,
            (def, owner_def),
            actual,
            (template, hint),
            context,
            resumed,
        )? {
            InherentCaptureOutcome::Resolved(capture) => capture,
            InherentCaptureOutcome::Deferred(term) => {
                let ConstantContext::Expression { reachable } = context else {
                    unreachable!();
                };
                self.scratch
                    .deferred_constants
                    .ensure()
                    .push(DeferredConstant::Inherent {
                        site,
                        def,
                        prefix,
                        actual,
                        annotation,
                        term,
                        reachable,
                    });
                return Ok(Value::new(term));
            }
        };
        let ty = if let Some(ty) = capture.ty.concrete() {
            if self.checker.typed.constant_publication.is_some() {
                self.checker.publish_constant_result(site, owner_def, ty);
            }
            let ty = self.normalize_required_type(site, ty)?;
            self.form_early_constant_result(site, ty, Some(def))?;
            ty.into()
        } else {
            capture.ty
        };
        if self.checker.inspect_traits {
            self.checker
                .typed
                .associated
                .paths
                .push((site, def, owner_def, prefix, annotation));
        }
        self.record_associated_constant(
            site,
            (capture.written, capture.written),
            Some(ConstantDispatch {
                selected: capture.selected,
                implementation: None,
            }),
            context,
        )?;
        Ok(Value::new(ty))
    }

    fn form_early_constant_result(
        &mut self,
        site: Site,
        ty: TypeId,
        selected: Option<DefId>,
    ) -> Result<()> {
        if let Some(ValueDemand::Discarded { tuple, operand }) = self.const_value_demand
            && operand == site
            && matches!(self.checker.typed.types.get(ty), Shape::Aggregate(..))
        {
            // The tuple checks the discarded value's type. Evaluation can
            // leave its initializer pending. Stage its storage requirement
            // with the containing tuple.
            self.scratch.tuple_constant_results.push((tuple, ty));
            return Ok(());
        }
        if self.const_query
            && !self.checker.status.aggregate_properties_ready
            && !matches!(
                self.checker.typed.types.get(ty),
                Shape::Primitive(_) | Shape::Never | Shape::Parameter(..)
            )
        {
            self.checker.require_const_type_properties(ty)?;
            self.prove_selected_constant_result(site, ty, selected)?;
        }
        Ok(())
    }

    fn prove_selected_constant_result(
        &mut self,
        site: Site,
        ty: TypeId,
        selected: Option<DefId>,
    ) -> Result<()> {
        if self.prove_early_constant_result(site, ty)?
            && self.checker.inspect_traits
            && let Some(selected) = selected
        {
            self.checker
                .record_early_constant_result_formation(selected, ty)?;
        }
        Ok(())
    }

    pub(super) fn finish_tuple_constant_results(
        &mut self,
        first: usize,
        fields: &[Term],
    ) -> Result<Term> {
        let mut formed = None;
        let end = self.scratch.tuple_constant_results.len();
        for index in first..end {
            let (tuple, ty) = self.scratch.tuple_constant_results[index];
            // Form the declaration's field templates before publishing the
            // tuple. Applied projected storage can be completed afterward.
            if formed.is_some() {
                self.checker.require_const_type_properties(ty)?;
            } else {
                let scratch = &mut self.scratch.terms;
                let mut publish = |types: &mut Types| {
                    formed = Some(scratch.structure(types, Shape::Tuple(List::EMPTY), fields));
                };
                self.checker
                    .require_const_type_properties_after_fields(ty, Some(&mut publish))?;
            }
            self.prove_selected_constant_result(tuple, ty, None)?;
        }
        self.scratch.tuple_constant_results.truncate(first);
        Ok(formed.unwrap_or_else(|| {
            self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Tuple(List::EMPTY),
                fields,
            )
        }))
    }

    fn pick_inherent_constant(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        actual: Term,
        known: Option<TypeId>,
        open: bool,
    ) -> Result<(Option<DefId>, InherentMatch)> {
        let Some(nominal) = self.inherent_receiver_head(actual) else {
            return Ok((None, InherentMatch::Incompatible));
        };
        self.checker
            .require_early_inherent_constants(site, nominal, name, known, open)?;
        let typed = &self.checker.typed;
        let closed = known.and_then(|ty| closed_shape(&typed.types, ty));
        let Some(candidates) = typed.traits.constants()?.inherent(nominal, name) else {
            return Ok((None, InherentMatch::Incompatible));
        };
        let count = candidates.count(closed);
        if count == 0 {
            return Ok((None, InherentMatch::Incompatible));
        }
        self.prepare_trait_assumptions()?;
        let mut selected = None;
        let mut failure = InherentMatch::Incompatible;
        for index in 0..count {
            let typed = &self.checker.typed;
            let candidate = typed
                .traits
                .constants()?
                .inherent(nominal, name)
                .ok_or(Missing("inherent associated constant"))?
                .candidate(closed, index);
            let owner = typed
                .traits
                .constant_owner(candidate)
                .ok_or(Missing("owner of an associated constant"))?
                .self_def;
            let target = typed.definitions[owner.index()];
            let exact = known.is_some()
                && known == target
                && self.checker.owner_predicates(owner).is_empty();
            let outcome = if exact {
                InherentMatch::Applicable
            } else {
                self.probe_inherent_candidate(site, owner, actual)?
            };
            failure.record_unsatisfied(outcome);
            if matches!(outcome, InherentMatch::Applicable) && selected.replace(candidate).is_some()
            {
                return Err(self
                    .checker
                    .error(site, "multiple applicable inherent methods"));
            }
        }
        Ok((selected, failure))
    }

    fn known_constant_subject(&mut self, site: Site, subject: Term) -> Result<Option<TypeId>> {
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, subject)
            .map_err(|err| self.checker.error(site, err.message()))
    }

    pub(super) fn early_constant_owner_arguments(&self, arguments: &[Argument]) -> bool {
        if !self.const_query
            || !self.checker.inspect_traits
            || self.checker.header_readiness.is_none()
        {
            return false;
        }
        let mut has_regions = false;
        for &argument in arguments {
            match argument {
                Argument::Type(ty) => {
                    let Some(ty) = ty.concrete() else {
                        return false;
                    };
                    has_regions |= self.checker.typed.types.has_regions(ty);
                }
                Argument::Const(ConstArgument::Infer(_)) => return false,
                Argument::Const(_) => {}
            }
        }
        has_regions
    }

    fn early_constant_owner(&mut self, subject: Term) -> bool {
        if !self.const_query || !self.checker.inspect_traits {
            return false;
        }
        let (subject, shape) = self.shape(subject);
        if subject.concrete().is_some() {
            return false;
        }
        let Some(Shape::Aggregate(_, _, _, args)) = shape else {
            return false;
        };
        let types = &self.checker.typed.types;
        self.early_constant_owner_arguments(self.scratch.terms.item_arguments(types, subject, args))
    }

    fn inherent_constant_capture(
        &mut self,
        site: Site,
        (def, owner): (DefId, DefId),
        actual: Term,
        (template, hint): (TypeId, Option<Term>),
        context: ConstantContext,
        resumed: bool,
    ) -> Result<InherentCaptureOutcome> {
        let mut target = self.checker.typed.definition_type(owner)?;
        let arity = self
            .checker
            .typed
            .contracts
            .arities
            .get(&owner)
            .copied()
            .unwrap_or(0);
        let mut arguments = self.value_arguments(site, owner, &[])?;
        let projected = self.checker.typed.types.contains_projection(target);
        if arguments.is_empty()
            && arity == 0
            && !projected
            && self.checker.owner_predicates(owner).is_empty()
        {
            if actual.concrete().is_none() {
                // A value path opens the owner's omitted arguments, as in
                // `Oid::MAX` for `struct Oid<const N: usize = 3>`. The
                // selected impl's closed Self type decides them; defaults
                // apply only to a type path.
                self.relate(target.into(), actual, Relation::TraitEqual, site)?;
                let root = self.regions.root;
                let region_source = context.region_source(site, root, self.checker.inspect_traits);
                self.checker.typed.regions.extend(
                    self.scratch
                        .terms
                        .region_pairs
                        .iter()
                        .map(|&(left, right)| {
                            RegionFact::equality(root, region_source, left, right)
                        }),
                );
            }
            let use_ = ConstantUse {
                declaration: def,
                lifetimes: List::EMPTY,
                arguments: List::EMPTY,
            };
            return Ok(InherentCaptureOutcome::Resolved(InherentCapture {
                ty: template.into(),
                written: use_,
                selected: use_,
            }));
        }
        let witness_base = self.regions.next;
        let lifetimes: Vec<_> = (0..arity)
            .map(|_| self.region_var(site, RegionOrigin::ItemArgument))
            .collect();
        let retain_opened =
            !lifetimes.is_empty() && !projected && self.early_constant_owner(actual);
        if retain_opened {
            // The selected declaration uses the body's opened lifetime slots
            // before its type and const arguments are inferred.
            target = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |_| None,
            )
            .with_region_arguments(&lifetimes)
            .apply_callable(target, false, &mut self.scratch.call_substitution)?
            .resolved_type()?;
            self.known_constant_subject(site, actual)?;
        }
        let mut pending = Vec::new();
        let mut substitute = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |def| self.checker.generics.argument(owner, &arguments, def),
        );
        if !retain_opened {
            substitute = substitute.with_region_arguments(&lifetimes);
        }
        if projected {
            substitute = substitute.collect_projections(&mut pending);
        }
        let pattern =
            substitute.apply_callable(target, false, &mut self.scratch.call_substitution)?;
        let actual = self.pattern_constant_subject(site, actual, context, false);
        self.relate(pattern, actual, Relation::TraitEqual, site)?;
        let pattern_pairs: Vec<_> = self.scratch.terms.region_pairs.clone();
        // A selected generic constant can expose its owner's parameters
        // through a different type, as `[Slot<T>; N]` exposes both T and N.
        // Match that shape before requiring a closed initializer identity.
        if let Some(expected) = hint
            && template != target
            && lifetimes.is_empty()
            && self.checker.typed.types.has_parameters(template)
            && !self.checker.typed.types.contains_projection(template)
            && !self.checker.typed.types.has_regions(template)
        {
            let result = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |def| self.checker.generics.argument(owner, &arguments, def),
            )
            .apply_reusing(template, &mut self.scratch.call_substitution)?;
            self.relate(result, expected, Relation::TraitEqual, site)?;
        }
        if !resumed
            && !self.const_query
            && matches!(context, ConstantContext::Expression { .. })
            && let Some(term) = self
                .defer_unresolved_inherent_constant(site, owner, template, &lifetimes, &arguments)?
        {
            return Ok(InherentCaptureOutcome::Deferred(term));
        }
        let root = self.regions.root;
        let region_source = context.region_source(site, root, self.checker.inspect_traits);
        let owner_equations = self.checker.typed.regions.len();
        self.checker.typed.regions.extend(
            pattern_pairs
                .iter()
                .map(|&(left, right)| RegionFact::equality(root, region_source, left, right)),
        );
        let premise_start = self.checker.typed.regions.len();
        for argument in &mut arguments {
            *argument = match *argument {
                // The type identifies the selected initializer. Storage is
                // demanded only where that initializer or its result uses it.
                Argument::Type(ty) => self.resolve_term(ty)?.into(),
                Argument::Const(value) => {
                    let value = self.scratch.terms.const_root(value);
                    if matches!(value, ConstArgument::Infer(_)) {
                        return Err(self.checker.error(site, "type annotations needed"));
                    }
                    Argument::Const(value)
                }
            };
        }
        let types = &mut self.checker.typed.types;
        let written = ConstantUse {
            declaration: def,
            lifetimes: types.region_lists.intern(&lifetimes),
            arguments: types.arguments.intern(&arguments),
        };
        let selected = if (self.const_query
            || self.checker.for_lowir && !self.checker.inspect_traits)
            && !lifetimes.is_empty()
            && !pattern_pairs.is_empty()
        {
            // The body retains the owner equations for its region proof.
            // An initializer dependency needs the caller's actual captures.
            let (arguments, lifetimes) = self
                .scratch
                .trait_work
                .witness_captures
                .get_or_insert_with(Box::default)
                .captures(
                    types,
                    witness_base,
                    pattern_pairs.iter().map(|&(owner, caller)| (caller, owner)),
                    written.arguments,
                    written.lifetimes,
                );
            ConstantUse {
                declaration: def,
                lifetimes,
                arguments,
            }
        } else {
            written
        };
        self.prove_inherent_constant_arguments(site, owner, &lifetimes, &arguments, context)?;
        if self.checker.inspect_traits {
            // Keep the proved premises ahead of the enclosing owner equations.
            self.checker.typed.regions[owner_equations..]
                .rotate_left(premise_start - owner_equations);
        }
        self.resolve_call_projections(
            site,
            pattern,
            pending,
            false,
            super::super::declarations::traits::projections::ProjectionInputs::Fixed,
        )?;
        if retain_opened {
            self.resolve_term(pattern)?;
        }
        let ty = self.inherent_constant_result(
            site,
            owner,
            template,
            written,
            (&arguments, &lifetimes),
            context,
        )?;
        let crate_data = &mut self.checker.typed;
        if let Some(publication) = &mut crate_data.constant_publication
            && let Shape::Aggregate(_, _, _, template) = crate_data.types.get(target)
        {
            publication.capture(self.regions.root, template, written, selected);
        }
        Ok(InherentCaptureOutcome::Resolved(InherentCapture {
            ty,
            written,
            selected,
        }))
    }

    fn defer_unresolved_inherent_constant(
        &mut self,
        site: Site,
        owner: DefId,
        template: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Option<Term>> {
        if !self.checker.typed.types.has_parameters(template) {
            return Ok(None);
        }
        let mut unresolved = false;
        for &argument in arguments {
            match argument {
                Argument::Type(ty) => {
                    if self
                        .scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, ty)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
                        .is_none()
                    {
                        unresolved = true;
                        break;
                    }
                }
                Argument::Const(value) => {
                    if matches!(
                        self.scratch.terms.const_root(value),
                        ConstArgument::Infer(_)
                    ) {
                        unresolved = true;
                        break;
                    }
                }
            }
        }
        if !unresolved {
            return Ok(None);
        }
        let term = if self.checker.typed.types.contains_projection(template) {
            self.scratch.terms.variable(Class::Any)
        } else {
            Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |def| self.checker.generics.argument(owner, arguments, def),
            )
            .with_region_arguments(lifetimes)
            .apply_reusing(template, &mut self.scratch.call_substitution)?
        };
        Ok(Some(term))
    }

    fn inherent_constant_result(
        &mut self,
        site: Site,
        owner: DefId,
        template: TypeId,
        written: ConstantUse,
        (arguments, lifetimes): (&[Argument], &[Region]),
        context: ConstantContext,
    ) -> Result<Term> {
        let runtime_expression =
            !self.const_query && matches!(context, ConstantContext::Expression { .. });
        if runtime_expression
            && let Some((previous, ty)) = self.scratch.last_constant_array
            && previous == written
        {
            return Ok(ty);
        }
        let types = &self.checker.typed.types;
        let array = if runtime_expression
            && let Shape::DependentArray(element, parameter) = types.get(template)
            && !types.contains_projection(element)
            && let Some(Argument::Const(length)) =
                self.checker.generics.argument(owner, arguments, parameter)
        {
            length.array().map(|length| (element, length))
        } else {
            None
        };
        let substitute = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |def| self.checker.generics.argument(owner, arguments, def),
        )
        .with_region_arguments(lifetimes);
        let Some((element, length)) = array else {
            return substitute.apply_reusing(template, &mut self.scratch.call_substitution);
        };
        let element = substitute.apply_reusing(element, &mut self.scratch.call_substitution)?;
        let element = element.resolved_type()?;
        let types = &mut self.checker.typed.types;
        if types.contains_projection(element) {
            // A substituted argument may introduce a projection even when
            // the declaration's element is an ordinary type parameter.
            return Ok(types.intern(Shape::Array(element, length)).into());
        }
        let ty = if self.checker.inspect_traits {
            // Publish the applied array with the body's finalized types.
            self.scratch
                .terms
                .defer_structure(Shape::Array(element.into(), length), &[])
        } else {
            types.intern(Shape::Array(element, length)).into()
        };
        self.scratch.last_constant_array = Some((written, ty));
        Ok(ty)
    }

    fn prove_inherent_constant_arguments(
        &mut self,
        site: Site,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
        context: ConstantContext,
    ) -> Result<()> {
        if self.checker.owner_predicates(owner).is_empty() {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        work.proof.prove_inherent_member(
            (self.checker, site, &mut self.scratch.terms),
            &work.assumptions,
            owner,
            lifetimes,
            arguments,
            self.regions.next,
        )?;
        work.proof
            .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
        let root = self.regions.root;
        let rigid = arguments.iter().any(|&argument| match argument {
            Argument::Type(ty) => ty.may_have_parameters(&self.checker.typed.types),
            Argument::Const(value) => matches!(value, ConstArgument::Parameter(_)),
        });
        let region_source = context.region_source(site, root, self.checker.inspect_traits || rigid);
        self.checker
            .typed
            .contracts
            .uses
            .extend(work.proof.requirements.drain(..).map(|predicate| {
                let source = if matches!(predicate, Predicate::Region(..) | Predicate::Type(..)) {
                    region_source
                } else {
                    site
                };
                (root, source, predicate)
            }));
        self.checker.typed.regions.extend(
            work.proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(root, region_source, left, right)),
        );
        Ok(())
    }

    fn pattern_constant_subject(
        &mut self,
        site: Site,
        subject: Term,
        context: ConstantContext,
        dispatch: bool,
    ) -> Term {
        if !self.checker.inspect_traits || !matches!(context, ConstantContext::Pattern) {
            return subject;
        }
        let Some(ty) = self.scratch.terms.root(subject).concrete() else {
            return subject;
        };
        let typed = &self.checker.typed;
        if !typed.types.has_regions(ty)
            || !self
                .scratch
                .region_types
                .summary(typed, ty)
                .free
                .iter()
                .any(|region| matches!(region, Region::Bound { depth: 0, .. }))
        {
            return subject;
        }
        // The requesting body's binders remain separate from the selected
        // impl's slots, including when evaluation has no lifetime inputs.
        if dispatch {
            self.open_dispatch_aliases(site);
        } else {
            self.retain_universal_aliases(site);
        }
        self.alias_constant_subject(ty)
    }

    fn shorthand_constant_receiver(&mut self, site: Site, goal: &Goal) -> Term {
        let subject = goal.subject;
        let count = self.scratch.trait_work.universal_count;
        if !self.checker.inspect_traits
            || count == 0
            || goal.lifetimes == List::EMPTY
            || !goal.arguments.is_empty()
        {
            return subject;
        }
        let types = &self.checker.typed.types;
        let Some(ty) = subject.concrete() else {
            return subject;
        };
        let Shape::Aggregate(_, _, regions, List::EMPTY) = types.get(ty) else {
            return subject;
        };
        if !types
            .region_lists
            .get(regions)
            .iter()
            .any(|&region| matches!(region, Region::Bound { depth: 0, index } if index < count))
        {
            return subject;
        }
        // Every free region of a lifetime-only receiver is in its argument
        // list. The caller can open it without walking the receiver's fields.
        self.open_dispatch_aliases(site);
        self.alias_constant_subject(ty)
    }

    fn alias_constant_subject(&mut self, ty: TypeId) -> Term {
        let mut arguments = [Argument::Type(ty.into())];
        self.alias_callable_type_arguments(&mut arguments);
        let [Argument::Type(subject)] = arguments else {
            unreachable!();
        };
        subject
    }

    fn record_associated_constant(
        &mut self,
        site: Site,
        (use_, mut evaluation): (ConstantUse, ConstantUse),
        dispatch: Option<ConstantDispatch>,
        context: ConstantContext,
    ) -> FactResult<()> {
        if self.const_query {
            self.checker.note_associated_constant_argument();
        }
        let associated_initializer = self.associated_initializer();
        if associated_initializer && dispatch.is_none() {
            // A symbolic dependency is instantiated in its initializer's
            // declaration environment. Proof-only aliases belong to the body.
            (evaluation.arguments, evaluation.lifetimes) =
                self.scratch.trait_work.constant_declaration_captures(
                    &mut self.checker.typed.types,
                    evaluation.arguments,
                    evaluation.lifetimes,
                );
        }
        let needs_scope = self.checker.for_lowir
            && dispatch
                .map_or(evaluation, |dispatch| dispatch.selected)
                .has_regions(&self.checker.typed.types);
        let constants = self.checker.typed.traits.constants_mut()?;
        let first = constants.record_use(site, use_, dispatch, evaluation);
        if self.checker.constants.inspect
            && first
            && !associated_initializer
            && matches!(context, ConstantContext::Expression { .. })
        {
            constants.inspection_uses.push(site);
        }
        if needs_scope {
            let root = self.regions.root;
            constants.record_replay_scope(
                site,
                root,
                self.inline_parent.unwrap_or(root),
                matches!(context, ConstantContext::Expression { .. }) && self.initializer.is_none(),
            );
        }
        if associated_initializer {
            constants
                .dependencies
                .entry(self.regions.root)
                .or_default()
                .push(site);
        } else if self.initializer.is_some() {
            constants.compile_time_roots.insert(self.regions.root);
        }
        let def = dispatch.map_or(use_.declaration, |dispatch| dispatch.selected.declaration);
        self.checker.references.insert(site, def);
        if self.checker.requests.bodies {
            self.checker.typed.links.push((
                site,
                if context.reachable() && self.retain_dependencies && self.initializer.is_none() {
                    NodeLink::Data(def)
                } else {
                    NodeLink::Binding(def)
                },
            ));
        }
        Ok(())
    }

    fn check_constant_member_arguments(&self, member: Site) -> Result<()> {
        if matches!(self.checker.syntax(member), Syntax::Applied(..))
            || matches!(self.checker.syntax(member), Syntax::Path(_, segments)
                if self.checker.children(member, segments).len() != 1
                    || self.checker.children(member, segments).any(|segment| matches!(self.checker.syntax(segment), Syntax::Applied(..))))
        {
            return Err(self
                .checker
                .error(member, "incorrect number of type and const arguments"));
        }
        Ok(())
    }
}
