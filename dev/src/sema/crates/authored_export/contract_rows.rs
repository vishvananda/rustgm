//! Input rows retain actual source roles and qualifiers, never legacy permissions.
use super::{DeclarationRef, Declarations, DefId, Stage, canonical_nodes::Context, g, s};
use crate::{
    resolve::unit::NodeKey,
    support::{bindings::LangItem, constness::Constness, hash::HashMap, retained},
    types::{
        GenericArgs, TypeId,
        arguments::Argument,
        parameters::{
            clauses::Clause,
            predicates::{Bound, Predicate},
        },
        traits::ApplicationId,
    },
};

#[derive(Default)]
pub(super) struct Index {
    sites: HashMap<(DeclarationRef, NodeKey), u32>,
    applications: HashMap<(Predicate, Context), s::TraitApplicationRef>,
    pub(super) regions: HashMap<(DeclarationRef, u32), s::SlotRef>,
    pub(super) selected_methods: Option<Box<HashMap<DefId, s::TraitApplicationRef>>>,
}

impl Stage {
    pub(crate) fn site(
        &mut self,
        owner: DeclarationRef,
        source: NodeKey,
    ) -> Result<u32, &'static str> {
        self.charge(1)?;
        if let Some(&site) = self.inputs.sites.get(&(owner, source)) {
            return Ok(site);
        }
        self.reserve(retained::new_map::<(DeclarationRef, NodeKey), u32>(1))?;
        let row = self
            .rows
            .declarations
            .get_mut(owner.0 as usize)
            .ok_or("source input site has no actual declaration")?;
        let site = row.sites;
        row.sites = site
            .checked_add(1)
            .ok_or("source declaration site overflow")?;
        self.inputs.sites.insert((owner, source), site);
        Ok(site)
    }

    pub(super) fn clause(
        &mut self,
        facts: &Declarations,
        input: crate::sema::declaration_inputs::Input,
        context: Context,
        self_subject: Option<s::SlotRef>,
    ) -> Result<u32, &'static str> {
        self.charge(1)?;
        let source = input
            .source
            .source()
            .ok_or("source export input lacks actual source provenance")?;
        let site = self.site(context.owner, source)?;
        let (predicate, binder, inner) = match input.value {
            Clause::UnstableFeature(id) => {
                if self.bootstrap_bindings() {
                    return Err("bootstrap crate cannot publish a source feature annotation");
                }
                if self_subject.is_some() {
                    return Err("feature requirement cannot claim a typed Self subject");
                }
                let name = facts
                    .types
                    .feature_name(id)
                    .ok_or("source feature clause has a foreign canonical identity")?;
                self.charge(name.len().saturating_add(1))?;
                self.reserve(name.len().saturating_add(4 * size_of::<s::Clause>()))?;
                let index = u32::try_from(self.rows.clauses.len())
                    .map_err(|_| "source feature clause table overflow")?;
                self.rows.clauses.push(s::Clause {
                    owner: context.owner,
                    site,
                    binder: None,
                    requirement: s::Requirement::UnstableFeature(name.into()),
                    self_subject: None,
                });
                return Ok(index);
            }
            Clause::Predicate(predicate) => (predicate, None, context),
            Clause::ForAll(id) => {
                let actual = facts
                    .types
                    .quantified(id)
                    .ok_or("source clause binder is unknown")?;
                let inner = self.frame(
                    context.owner,
                    context.frame,
                    s::BinderKind::Clause,
                    actual.bound_regions,
                )?;
                (actual.predicate, Some(self.binder(inner)?), inner)
            }
        };
        let requirement = self.requirement(facts, predicate, inner)?;
        self.reserve(4 * size_of::<s::Clause>())?;
        let id =
            u32::try_from(self.rows.clauses.len()).map_err(|_| "source clause table overflow")?;
        self.rows.clauses.push(s::Clause {
            owner: context.owner,
            site,
            binder,
            requirement,
            self_subject,
        });
        Ok(id)
    }

    pub(crate) fn requirement(
        &mut self,
        facts: &Declarations,
        predicate: Predicate,
        context: Context,
    ) -> Result<s::Requirement, &'static str> {
        self.charge(1)?;
        if let Some((application, effect)) = predicate.bound.trait_parts() {
            return Ok(s::Requirement::Trait {
                application: self.trait_application(facts, predicate.ty, application, context)?,
                effect,
            });
        }
        match predicate.bound {
            Bound::Outlives(region) => Ok(s::Requirement::TypeOutlives {
                subject: self.ty(facts, predicate.ty, context)?,
                shorter: self.region(region, context)?,
            }),
            Bound::Copy | Bound::Clone | Bound::Sized => {
                if self.bootstrap_bindings() {
                    return Ok(s::Requirement::Bootstrap {
                        subject: self.ty(facts, predicate.ty, context)?,
                        bound: match predicate.bound {
                            Bound::Copy => s::BootstrapBound::Copy,
                            Bound::Clone => s::BootstrapBound::Clone,
                            _ => s::BootstrapBound::Sized,
                        },
                    });
                }
                let role = match predicate.bound {
                    Bound::Copy => LangItem::Copy,
                    Bound::Clone => LangItem::Clone,
                    _ => LangItem::Sized,
                };
                let declaration = facts
                    .source_bindings
                    .as_deref()
                    .ok_or("source builtin clause has no role catalog")?
                    .header_role(role)?
                    .ok_or("source builtin clause has no actual role declaration")?;
                let subject = self.ty(facts, predicate.ty, context)?;
                let declaration = self.address(declaration.definition)?;
                let arguments = self.arguments(facts, GenericArgs::EMPTY, context)?;
                let application = self.push_trait(s::TraitApplication {
                    declaration,
                    subject,
                    arguments,
                })?;
                Ok(s::Requirement::Trait {
                    application,
                    effect: Constness::Ordinary,
                })
            }
            Bound::Auto(marker) if self.declaration_policies() => {
                let declaration = facts
                    .source_bindings
                    .as_deref()
                    .ok_or("source auto-trait clause has no role catalog")?
                    .auto_marker(marker.lang_item(), true)?
                    .ok_or("source auto-trait clause has no actual role declaration")?;
                let subject = self.ty(facts, predicate.ty, context)?;
                let declaration = self.address(declaration.definition)?;
                let arguments = self.arguments(facts, GenericArgs::EMPTY, context)?;
                let application = self.push_trait(s::TraitApplication {
                    declaration,
                    subject,
                    arguments,
                })?;
                Ok(s::Requirement::Trait {
                    application,
                    effect: Constness::Ordinary,
                })
            }
            Bound::ProjectionEqual(value)
                if self.body_nodes()
                    && matches!(
                        facts.types.kind(predicate.ty),
                        Some(crate::types::Kind::Projection(_))
                    ) =>
            {
                Ok(s::Requirement::ProjectionEqual {
                    projection: self.ty(facts, predicate.ty, context)?,
                    value: self.ty(facts, value, context)?,
                })
            }
            _ => Err("source requirement form has no complete supported transport row"),
        }
    }

    pub(super) fn trait_application(
        &mut self,
        facts: &Declarations,
        subject: TypeId,
        application: ApplicationId,
        context: Context,
    ) -> Result<s::TraitApplicationRef, &'static str> {
        self.charge(1)?;
        let key = (
            Predicate {
                ty: subject,
                bound: Bound::Trait(application),
            },
            context,
        );
        if let Some(&id) = self.inputs.applications.get(&key) {
            return Ok(id);
        }
        let actual = facts
            .types
            .trait_application(application)
            .ok_or("source trait application is unknown")?;
        let declaration = self.address(DefId(actual.item.0))?;
        let subject = self.ty(facts, subject, context)?;
        let arguments = self.arguments(facts, actual.arguments, context)?;
        let id = self.push_trait(s::TraitApplication {
            declaration,
            subject,
            arguments,
        })?;
        self.budget.grow_map(&mut self.inputs.applications, 1)?;
        self.inputs.applications.insert(key, id);
        Ok(id)
    }

    pub(crate) fn address(&mut self, actual: DefId) -> Result<s::DeclarationAddress, &'static str> {
        if let Some(declaration) = self.definitions.get(actual.0 as usize).copied().flatten() {
            self.charge(1)?;
            return Ok(s::DeclarationAddress {
                artifact: s::ArtifactRef(0),
                declaration,
            });
        }
        self.dependency_address(actual)
    }

    pub(super) fn push_trait(
        &mut self,
        application: s::TraitApplication,
    ) -> Result<s::TraitApplicationRef, &'static str> {
        self.budget.grow_vec(&mut self.rows.trait_applications, 1)?;
        let id = s::TraitApplicationRef(
            u32::try_from(self.rows.trait_applications.len())
                .map_err(|_| "source trait application table overflow")?,
        );
        self.rows.trait_applications.push(application);
        Ok(id)
    }

    pub(crate) fn arguments(
        &mut self,
        facts: &Declarations,
        arguments: GenericArgs,
        context: Context,
    ) -> Result<g::Range, &'static str> {
        let actual = facts
            .types
            .arguments(arguments)
            .ok_or("source argument list is unknown")?;
        self.argument_rows(facts, actual, context)
    }

    /// A const argument's or array length's term: an evaluated value of a
    /// primitive const parameter type, or the rigid const parameter's own slot.
    pub(crate) fn const_term(
        &mut self,
        facts: &Declarations,
        term: crate::types::arguments::ConstId,
        context: Context,
    ) -> Result<s::ConstTerm, &'static str> {
        use crate::types::arguments::ConstKind;
        Ok(
            match facts
                .types
                .const_kind(term)
                .ok_or("source const argument is unknown")?
            {
                ConstKind::Value(value) => {
                    let ty = self.ty(facts, value.ty, context)?;
                    s::const_parameter_type(&self.rows.types, ty)?;
                    s::ConstTerm::Value(s::ConstValue {
                        ty,
                        bits: value.bits,
                    })
                }
                ConstKind::Parameter(parameter) => s::ConstTerm::Parameter(
                    *self
                        .graph
                        .parameters
                        .get(&parameter)
                        .ok_or("source const term uses an unreserved actual parameter slot")?,
                ),
                ConstKind::Aggregate(aggregate) if self.declaration_policies() => {
                    self.const_variant(facts, aggregate, context)?
                }
                ConstKind::Aggregate(_) => {
                    return Err("source aggregate const arguments are outside the initial profile");
                }
            },
        )
    }

    fn const_variant(
        &mut self,
        facts: &Declarations,
        aggregate: crate::types::arguments::trees::AggregateId,
        context: Context,
    ) -> Result<s::ConstTerm, &'static str> {
        use crate::types::{GenericArgs, Kind, arguments::trees::Aggregate};
        let Some(Aggregate::Fields {
            ty,
            variant: Some(ordinal),
            values: &[],
        }) = facts.types.aggregate_constant(aggregate)
        else {
            return Err("source aggregate const arguments require their complete field domain");
        };
        let Some(Kind::Adt(item, GenericArgs::EMPTY)) = facts.types.kind(ty) else {
            return Err("source enum const argument must name its closed enum");
        };
        let id = *facts
            .members
            .variants(item)
            .get(ordinal as usize)
            .ok_or("source enum const argument lost its actual variant")?;
        let declaration = self.variant(id)?;
        let ty = self.ty(facts, ty, context)?;
        Ok(s::ConstTerm::Variant(s::ConstVariant { ty, declaration }))
    }

    pub(super) fn argument_rows(
        &mut self,
        facts: &Declarations,
        actual: impl ExactSizeIterator<Item = Argument>,
        context: Context,
    ) -> Result<g::Range, &'static str> {
        // Children can append their own application lists. Stage this complete
        // list before appending, so its wire range never absorbs nested inputs.
        self.scratch(actual.len().saturating_mul(size_of::<s::Argument>()))?;
        let mut completed = Vec::with_capacity(actual.len());
        let mut terms = Vec::new();
        for argument in actual {
            self.charge(1)?;
            let value = match argument {
                Argument::Type(ty) => s::Argument::Type(self.ty(facts, ty, context)?),
                Argument::Lifetime(region) => s::Argument::Region(self.region(region, context)?),
                Argument::Const(term) if self.body_nodes() => {
                    terms.push(self.const_term(facts, term, context)?);
                    self.scratch(
                        completed
                            .capacity()
                            .saturating_mul(size_of::<s::Argument>())
                            .saturating_add(retained::vector(&terms)),
                    )?;
                    // Numbered below, when the staged list is appended.
                    s::Argument::Const(s::ConstRef(u32::MAX))
                }
                Argument::Const(_) => {
                    return Err("source const argument transport is not implemented");
                }
            };
            completed.push(value);
        }
        if !terms.is_empty() {
            // Terms are dense in argument-row order, like the rows naming them.
            let _ = self.cold()?;
            self.budget
                .grow_vec(&mut self.rows.cold_mut().consts, terms.len())?;
            let consts = &mut self.rows.cold_mut().consts;
            let mut next = consts.len();
            for argument in &mut completed {
                if let s::Argument::Const(reference) = argument {
                    *reference = s::ConstRef(
                        u32::try_from(next).map_err(|_| "source const term table overflow")?,
                    );
                    next += 1;
                }
            }
            consts.extend(terms);
        }
        let start = u32::try_from(self.rows.arguments.len())
            .map_err(|_| "source argument table overflow")?;
        self.charge(completed.len())?;
        self.budget
            .grow_vec(&mut self.rows.arguments, completed.len())?;
        self.rows.arguments.extend(completed);
        Ok(g::Range {
            start,
            end: u32::try_from(self.rows.arguments.len())
                .map_err(|_| "source argument table overflow")?,
        })
    }
}
