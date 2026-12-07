//! Declaration readiness checks installed data; original bodies remain unproved.
use super::{Catalog, DefId, DefKind, Graph, SignaturePort, s, slot_bindings};
use crate::{
    sema::model::Declarations,
    types::{ItemId, Kind, Primitive, TypeId, lifetime_proof::ScopeId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::sema) enum Readiness {
    Declaration,
    ValueBinding,
    /// Version thirteen: a named region formal of a provided function. It has
    /// no declaration cell; the consumer re-proves its owner's region scheme.
    RegionBinding,
}
impl Graph {
    pub(in crate::sema::crates::typed_headers) fn constant_original(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        definition: DefId,
    ) -> Result<Option<crate::support::crates::owner_catalog::BodyRef>, &'static str> {
        if facts.associated.owner(definition).is_some() {
            return Ok(
                match self.associated_constant(catalog, facts, definition)? {
                    Some((_, s::ConstantBody::Original(raw))) => Some(raw),
                    _ => None,
                },
            );
        }
        self.require_store(&facts.types)?;
        let descriptor = self.descriptor(catalog)?;
        if !descriptor.profile().declaration_policies() {
            return Ok(None);
        }
        let id = catalog.declaration(definition)?;
        let (provider, row, _) = catalog.declaration_coordinate(id)?;
        if provider != descriptor.identity() {
            return Ok(None);
        }
        catalog.validate_declaration(id, definition, DefKind::Const)?;
        let rows = descriptor.rows();
        let Some(s::HeaderRef::Constant(index)) = rows.header(row)? else {
            return Ok(None);
        };
        let s::ConstantBody::Original(raw) = rows.constants()[index as usize].body else {
            return Ok(None);
        };
        let parent = rows.declarations[row.0 as usize]
            .definition
            .parent
            .and_then(|parent| rows.declarations.get(parent.0 as usize))
            .map(|parent| parent.definition.kind);
        if !parent.is_some_and(s::DefinitionKind::owns_free_constant) {
            return Err("source free constant changed its installed lexical owner");
        }
        let cell = facts
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten();
        self.constant_ready(rows, row, cell)?;
        Ok(Some(raw))
    }

    pub(in crate::sema::crates::typed_headers) fn associated_constant(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        definition: DefId,
    ) -> Result<Option<(DefId, s::ConstantBody)>, &'static str> {
        use crate::sema::associated::OwnerKind;
        self.require_store(&facts.types)?;
        let descriptor = self.descriptor(catalog)?;
        if !descriptor.profile().declaration_policies() {
            return Ok(None);
        }
        let id = catalog.declaration(definition)?;
        let (provider, row, _) = catalog.declaration_coordinate(id)?;
        if provider != descriptor.identity() {
            return Ok(None);
        }
        catalog.validate_declaration(id, definition, DefKind::Const)?;
        let rows = descriptor.rows();
        let Some(s::HeaderRef::Constant(index)) = rows.header(row)? else {
            return Err("source associated constant lost its installed header");
        };
        let raw = &rows.declarations[row.0 as usize];
        let parent = raw
            .definition
            .parent
            .ok_or("source associated constant has no parent")?;
        let body = rows.constants()[index as usize].body;
        let owner = catalog.definition_at(provider, parent)?;
        let actual = facts
            .associated
            .owner(definition)
            .and_then(|id| facts.associated.get(id))
            .copied()
            .ok_or("source constant lost its actual associated owner")?;
        match (rows.header(parent)?, actual.kind) {
            (Some(s::HeaderRef::Trait(_)), OwnerKind::Trait { definition, .. })
                if definition == owner && !body.evaluated() => {}
            (Some(s::HeaderRef::Implementation(index)), OwnerKind::ImportedImpl(_))
                if actual.self_definition == owner
                    && rows.implementations[index as usize]
                        .trait_application
                        .is_some()
                    && matches!(body, s::ConstantBody::Original(_)) => {}
            (Some(s::HeaderRef::Implementation(index)), OwnerKind::ImportedInherent(_))
                if actual.self_definition == owner
                    && rows.implementations[index as usize].inherent_constant_owner()
                    && matches!(body, s::ConstantBody::Original(_)) => {}
            (_, OwnerKind::ImportedInherent(_)) if body.evaluated() => {
                return Ok(None);
            }
            _ => {
                return Err("source associated constant changed its installed trait or impl owner");
            }
        }
        self.owner(actual)?;
        let cell = facts
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten();
        self.constant_ready(rows, row, cell)?;
        Ok(Some((owner, body)))
    }

    pub(in crate::sema::crates::typed_headers) fn readiness(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        headers: &super::super::Headers,
        definition: DefId,
        steps: &mut usize,
    ) -> Result<Readiness, &'static str> {
        *steps = steps.saturating_add(1);
        self.require_store(&facts.types)?;
        let descriptor = self.descriptor(catalog)?;
        let id = catalog.declaration(definition)?;
        let (owner, row, _) = catalog.declaration_coordinate(id)?;
        if owner != descriptor.identity() {
            return Err("source declaration readiness belongs to a foreign artifact");
        }
        let rows = descriptor.rows();
        let raw = rows
            .declarations
            .get(row.0 as usize)
            .ok_or("source readiness declaration is outside its actual table")?;
        catalog.validate_declaration(id, definition, slot_bindings::kind(raw.definition.kind))?;
        let cell = facts
            .definitions
            .get(definition.0 as usize)
            .ok_or("source readiness declaration is outside its semantic cells")?;
        match raw.definition.kind {
            s::DefinitionKind::AssociatedType => {
                self.associated_ready(catalog, facts, definition, row, *cell)?;
            }
            s::DefinitionKind::Variant => {
                Self::variant_ready(rows, facts, (definition, row), *cell)?;
            }
            s::DefinitionKind::Struct | s::DefinitionKind::Enum => {
                self.nominal_ready(rows, facts, (definition, row), *cell)?;
            }
            s::DefinitionKind::Module => {
                if cell.is_some() || rows.header(row)?.is_some() {
                    return Err("source module readiness requires its actual typeless module");
                }
                if descriptor.profile().module_contracts() {
                    descriptor.module_contracts()?.require_module(row)?;
                } else if row != self.root_row {
                    return Err("legacy source module readiness requires its actual root");
                }
            }
            s::DefinitionKind::Trait => {
                if cell.is_some() {
                    return Err("source trait readiness cannot invent a value type");
                }
                self.trait_ready(catalog, facts, definition, row, steps)?;
            }
            s::DefinitionKind::Function => {
                self.function_ready(catalog, facts, headers, definition, steps)?;
            }
            s::DefinitionKind::Constant => self.constant_ready(rows, row, *cell)?,
            s::DefinitionKind::AnonymousConstant => {
                if cell.is_some() || rows.header(row)?.is_some() {
                    return Err("anonymous constant scope cannot have a typed header");
                }
            }
            s::DefinitionKind::TypeAlias => {
                self.alias_ready(rows, facts, (definition, row), *cell, steps)?;
            }
            s::DefinitionKind::TraitAlias => {
                self.trait_alias(facts, row, definition)?;
                Self::scope_ready(facts, definition)?;
            }
            s::DefinitionKind::Static => self.static_ready(rows, row, *cell)?,
            s::DefinitionKind::ForeignType => {
                // The actual definition is already authenticated above.
                if cell.and_then(|ty| facts.types.kind(ty))
                    != Some(Kind::Foreign(ItemId(definition.0)))
                {
                    return Err("source foreign readiness lost its actual opaque type");
                }
            }
            s::DefinitionKind::Primitive => Self::primitive_ready(raw, *cell)?,
            s::DefinitionKind::SelfType => {
                self.self_type_ready(rows, facts, definition, raw.definition.parent, *cell)?;
            }
            kind @ (s::DefinitionKind::TypeParameter | s::DefinitionKind::ConstParameter) => {
                let parent = raw
                    .definition
                    .parent
                    .ok_or("source formal readiness lacks its actual owner")?;
                let owner = catalog.definition_at(owner, parent)?;
                if kind == s::DefinitionKind::ConstParameter {
                    Self::const_formal_ready(facts, definition, owner, *cell)?;
                } else {
                    Self::formal_ready(facts, definition, owner, *cell)?;
                }
            }
            s::DefinitionKind::ValueParameter | s::DefinitionKind::Local => {
                if cell.is_some() || rows.header(row)?.is_some() {
                    return Err("source body-local readiness cannot install declaration types");
                }
                Self::value_binding_ready(raw, rows)?;
                return Ok(Readiness::ValueBinding);
            }
            s::DefinitionKind::RegionParameter => {
                let typed = cell.is_some() || rows.header(row)?.is_some();
                Self::region_binding_ready(raw, rows, descriptor.profile().body_nodes(), typed)?;
                return Ok(Readiness::RegionBinding);
            }
        }
        Ok(Readiness::Declaration)
    }

    fn primitive_ready(raw: &s::Declaration, cell: Option<TypeId>) -> Result<(), &'static str> {
        let tag = Primitive::ALL
            .into_iter()
            .find(|tag| Some(tag.name()) == raw.name.as_deref())
            .ok_or("source primitive readiness has an unknown spelling")?;
        if cell != Some(TypeId::primitive(tag)) {
            return Err("source primitive readiness lost its actual primitive type");
        }
        Ok(())
    }

    fn self_type_ready(
        &self,
        rows: s::ValidatedView<'_>,
        facts: &Declarations,
        definition: DefId,
        parent: Option<crate::support::crates::owner_catalog::DeclarationRef>,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        if let Some(parent) = parent
            && matches!(rows.header(parent)?, Some(s::HeaderRef::TraitAlias(_)))
        {
            let owner = self
                .origins
                .definition_at(rows.descriptor().identity(), parent)?;
            let alias = self.trait_alias(facts, parent, owner)?;
            if alias.self_definition != definition || cell != Some(alias.schema.self_type) {
                return Err("source alias Self readiness changed its actual owner/type cell");
            }
        } else {
            let owner = self.installed_owner(facts, definition)?;
            let schema = facts
                .associated
                .schema(definition)
                .ok_or("source Self readiness lacks its actual completed schema")?;
            if owner.self_definition != definition || cell != Some(schema.self_type) {
                return Err("source Self readiness changed its actual owner/type cell");
            }
        }
        Self::scope_ready(facts, definition)
    }

    fn nominal_ready(
        &self,
        rows: s::ValidatedView<'_>,
        facts: &Declarations,
        (definition, row): (DefId, crate::support::crates::owner_catalog::DeclarationRef),
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let Some(s::HeaderRef::Nominal(index)) = rows.header(row)? else {
            return Err("source nominal readiness lost its actual header");
        };
        let ty = self
            .ty(rows.nominals[index as usize].self_type)
            .map_err(|_| "source nominal readiness lost its mapped type")?;
        if cell != Some(ty) || facts.aggregates.get(ItemId(definition.0)).is_none() {
            return Err("source nominal readiness lost its completed actual shape");
        }
        Self::scope_ready(facts, definition)
    }

    fn static_ready(
        &self,
        rows: s::ValidatedView<'_>,
        row: crate::support::crates::owner_catalog::DeclarationRef,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let Some(s::HeaderRef::Static(index)) = rows.header(row)? else {
            return Err("source static readiness lost its actual header");
        };
        let header = rows
            .statics()
            .and_then(|statics| statics.headers.get(index as usize))
            .ok_or("source static readiness lost its allocation row")?;
        if header.declaration != row
            || cell
                != Some(
                    self.ty(header.ty)
                        .map_err(|_| "source static has no mapped type")?,
                )
        {
            return Err("source static readiness changed its canonical type");
        }
        Ok(())
    }

    fn alias_ready(
        &self,
        rows: s::ValidatedView<'_>,
        facts: &Declarations,
        (definition, row): (DefId, crate::support::crates::owner_catalog::DeclarationRef),
        cell: Option<crate::types::TypeId>,
        steps: &mut usize,
    ) -> Result<(), &'static str> {
        let Some(s::HeaderRef::TypeAlias(index)) = rows.header(row)? else {
            return Err("source alias readiness lost its actual type header");
        };
        let alias = &rows.type_aliases()[index as usize];
        let target = self
            .ty(alias.target)
            .map_err(|_| "source alias target is unmapped")?;
        let scoped = facts.types.contains_parameters(target) == Some(true);
        if alias.declaration != row
            || cell != Some(target)
            || facts.associated.owner(definition).is_some()
            || facts.generics.parameters.contains_key(&definition) != scoped
            || facts.lifetimes.parameters.contains_key(&definition)
        {
            return Err("source alias readiness changed its target or owner");
        }
        if scoped {
            Self::scope_ready(facts, definition)?;
            *steps = steps.saturating_add(rows.alias_normalization_lookup_work());
            self.alias_normalizations_ready(
                facts,
                definition,
                target,
                rows.alias_normalizations(row),
                steps,
            )?;
        }
        Ok(())
    }

    fn alias_normalizations_ready(
        &self,
        facts: &Declarations,
        definition: DefId,
        target: crate::types::TypeId,
        records: &[s::AliasNormalization],
        steps: &mut usize,
    ) -> Result<(), &'static str> {
        let error = "source alias readiness changed its deferred projection proof";
        if records.is_empty() {
            let projected = facts
                .types
                .contains_projections(target)
                .ok_or("source alias target has no installed projection summary")?;
            return if facts
                .alias_requirements
                .source_target(definition, target, projected)
            {
                Ok(())
            } else {
                Err(error)
            };
        }
        let actual = facts.alias_requirements.source_normalizations(definition)?;
        *steps = steps.saturating_add(records.len());
        if actual.len() != records.len() {
            return Err(error);
        }
        for (&(scope, ty), record) in actual.iter().zip(records) {
            if scope != ScopeId::ROOT || Some(ty) != self.ty(record.target).ok() {
                return Err(error);
            }
        }
        Ok(())
    }

    fn associated_ready(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        definition: DefId,
        row: crate::support::crates::owner_catalog::DeclarationRef,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let descriptor = self.descriptor(catalog)?;
        let rows = descriptor.rows();
        let owner = descriptor.identity();
        let index = match rows.header(row)? {
            Some(s::HeaderRef::AssociatedType(index)) => index,
            Some(s::HeaderRef::AssociatedDefinition(index)) => {
                let row = rows
                    .associated_definitions()
                    .get(index as usize)
                    .ok_or("associated definition readiness lost its actual row")?;
                return self.definition_ready(facts, definition, *row, cell);
            }
            _ => return Err("associated type readiness lost its actual header"),
        };
        let header = &rows.associated_types[index as usize];
        let projection = self
            .ty(header.projection)
            .map_err(|_| "associated type readiness lost its canonical projection")?;
        let contract = facts
            .associated
            .type_contract(definition)
            .ok_or("associated type readiness lacks its actual completed contract")?;
        let schema = facts
            .types
            .projection_schema(ItemId(definition.0))
            .ok_or("associated type readiness lacks its actual schema")?;
        if cell != Some(projection)
            || contract.projection != projection
            || schema.trait_item.0 != catalog.definition_at(owner, header.parent)?.0
            || schema.sized != header.sized
            || schema.copies.copy != header.copy
            || schema.copies.clone_ != header.clone_
            || facts.associated.trait_owner(definition)
                != Some(crate::resolve::model::DefId(schema.trait_item.0))
        {
            return Err("associated type readiness changed its actual owner/projection");
        }
        Self::scope_ready(facts, definition)?;
        Ok(())
    }
    /// An imported impl's result definition is ready only as the value cell of
    /// its own installed impl member. Its trait binding is checked at install
    /// and again by the impl's fresh conformance proof.
    fn definition_ready(
        &self,
        facts: &Declarations,
        definition: DefId,
        row: s::AssociatedDefinition,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let owner = self.installed_owner(facts, definition)?;
        if !matches!(
            owner.kind,
            crate::sema::associated::OwnerKind::ImportedImpl(_)
        ) || cell
            != Some(
                self.ty(row.value)
                    .map_err(|_| "associated definition readiness lost its value recipe")?,
            )
        {
            return Err("associated definition readiness changed its actual impl/value binding");
        }
        Self::scope_ready(facts, definition)
    }
    /// Every variant has its installed constructor entry; a record variant
    /// has no value cell, and every other variant has one.
    fn variant_ready(
        rows: s::ValidatedView<'_>,
        facts: &Declarations,
        (definition, row): (DefId, crate::support::crates::owner_catalog::DeclarationRef),
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        if cell.is_some() == rows.record_variant(row)?
            || facts.members.constructor(definition).is_none()
        {
            return Err("source variant readiness lost its installed constructor");
        }
        Ok(())
    }
    /// Version thirteen: a constant's cell is its header's type; its value is
    /// seeded from the same row after readiness.
    fn constant_ready(
        &self,
        rows: s::ValidatedView<'_>,
        row: crate::support::crates::owner_catalog::DeclarationRef,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let Some(s::HeaderRef::Constant(index)) = rows.header(row)? else {
            return Err("source constant readiness lost its installed value type");
        };
        let header = rows
            .constants()
            .get(index as usize)
            .ok_or("source constant readiness lost its installed value type")?;
        if cell.is_none() || cell != self.ty(header.ty).ok() {
            return Err("source constant readiness lost its installed value type");
        }
        Ok(())
    }
    fn value_binding_ready(
        binding: &s::Declaration,
        rows: s::ValidatedView<'_>,
    ) -> Result<(), &'static str> {
        if binding.local.is_some() {
            return Ok(());
        }
        let parent = binding
            .definition
            .parent
            .ok_or("source value binding lacks its actual function parent")?;
        let Some(s::HeaderRef::Function(index)) = rows.header(parent)? else {
            return Err("source value binding lacks its actual function header");
        };
        // The sealed formal ledger established membership in the actual header.
        // A retained intrinsic has header formals and no Rust body locals.
        if binding.definition.kind != s::DefinitionKind::ValueParameter
            || !matches!(
                rows.functions[index as usize].body,
                s::FunctionBody::Absent
                    | s::FunctionBody::CompilerOperation(_)
                    | s::FunctionBody::Intrinsic(_)
            )
        {
            return Err("source provided value binding omitted its actual original local");
        }
        Ok(())
    }

    /// The sealed ledger binds the name to its actual owner's region slot.
    /// A lifetime formal installs no declaration type.
    fn region_binding_ready(
        binding: &s::Declaration,
        rows: s::ValidatedView<'_>,
        wider: bool,
        typed: bool,
    ) -> Result<(), &'static str> {
        if !wider {
            return Err("source named lifetime readiness requires its wider callable profile");
        }
        if typed {
            return Err("source named lifetime readiness cannot install declaration types");
        }
        let parent = binding
            .definition
            .parent
            .ok_or("source named lifetime lacks its actual function parent")?;
        let declaration_policies = rows.descriptor().profile().declaration_policies();
        let index = match rows.header(parent)? {
            Some(s::HeaderRef::Function(index)) => index,
            // A struct or enum's own lifetime is its template argument; the
            // nominal header binds it and nothing else is installed for it.
            Some(s::HeaderRef::Nominal(_)) => return Ok(()),
            Some(s::HeaderRef::Trait(index))
                if declaration_policies && rows.traits[index as usize].region_captures != 0 =>
            {
                return Ok(());
            }
            Some(s::HeaderRef::AssociatedType(_) | s::HeaderRef::AssociatedDefinition(_))
                if declaration_policies =>
            {
                return Ok(());
            }
            // A constant's function-pointer type can bind named lifetimes.
            // The sealed callable recipe owns them; the name installs no type.
            Some(s::HeaderRef::Constant(_)) if declaration_policies => return Ok(()),
            // The implementation's region belongs to its captured frame.
            Some(s::HeaderRef::Implementation(index))
                if rows.implementations.get(index as usize).is_some_and(|row| {
                    (declaration_policies || row.trait_application.is_none())
                        && row.region_captures != 0
                }) =>
            {
                return Ok(());
            }
            _ => return Err("source named lifetime lacks its actual function header"),
        };
        match rows.functions[index as usize].body {
            s::FunctionBody::Original(_)
            | s::FunctionBody::GeneratedAsync(_)
            | s::FunctionBody::GeneratedResumable { .. } => Ok(()),
            s::FunctionBody::Absent if declaration_policies => Ok(()),
            _ => Err("source named lifetime requires its actual provided original"),
        }
    }

    fn formal_ready(
        facts: &Declarations,
        definition: DefId,
        owner: DefId,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        let Some(Kind::Parameter(parameter)) = cell.and_then(|ty| facts.types.kind(ty)) else {
            return Err("source formal readiness lacks its actual parameter cell");
        };
        let actual = facts
            .types
            .parameter(parameter)
            .ok_or("source formal readiness lost its actual parameter identity")?;
        let formal = facts
            .generics
            .parameters
            .get(&owner)
            .and_then(|parameters| parameters.get(actual.index as usize))
            .ok_or("source formal readiness omitted its actual original slot")?;
        if actual.owner != ItemId(owner.0)
            || formal.binding != definition
            || Some(formal.argument) != cell.map(crate::types::arguments::Argument::Type)
        {
            return Err("source formal readiness changed its actual parameter owner/slot");
        }
        Ok(())
    }

    /// A const formal's cell is its parameter type, and its owner's slot at
    /// the parameter's index names its own rigid const term.
    fn const_formal_ready(
        facts: &Declarations,
        definition: DefId,
        owner: DefId,
        cell: Option<crate::types::TypeId>,
    ) -> Result<(), &'static str> {
        use crate::types::arguments::{Argument, ConstKind};
        let term = facts
            .generics
            .constants
            .get(&definition)
            .copied()
            .ok_or("source const formal readiness lacks its actual const term")?;
        let Some(ConstKind::Parameter(parameter)) = facts.types.const_kind(term) else {
            return Err("source const formal readiness lost its rigid parameter");
        };
        let actual = facts
            .types
            .parameter(parameter)
            .ok_or("source formal readiness lost its actual parameter identity")?;
        let formal = facts
            .generics
            .parameters
            .get(&owner)
            .and_then(|parameters| parameters.get(actual.index as usize))
            .ok_or("source formal readiness omitted its actual original slot")?;
        let crate::types::parameters::ParameterKind::Const { ty } = actual.kind else {
            return Err("source const formal readiness names a type parameter");
        };
        if actual.owner != ItemId(owner.0)
            || formal.binding != definition
            || formal.argument != Argument::Const(term)
            || cell != Some(ty)
        {
            return Err("source formal readiness changed its actual parameter owner/slot");
        }
        Ok(())
    }

    fn installed_owner(
        &self,
        facts: &Declarations,
        definition: DefId,
    ) -> Result<crate::sema::associated::Owner, &'static str> {
        let owner = facts
            .associated
            .owner(definition)
            .and_then(|id| facts.associated.get(id))
            .copied()
            .ok_or("source declaration readiness lacks its actual installed owner")?;
        facts.associated.require_imported(owner)?;
        self.owner(owner)?;
        Ok(owner)
    }

    pub(super) fn trait_ready(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        definition: DefId,
        row: crate::support::crates::owner_catalog::DeclarationRef,
        steps: &mut usize,
    ) -> Result<(), &'static str> {
        let owner = self.installed_owner(facts, definition)?;
        let schema = facts
            .associated
            .schema(definition)
            .ok_or("source trait readiness lacks its completed schema")?;
        let members = facts
            .associated
            .owner(definition)
            .and_then(|id| facts.associated.owner_members(id))
            .ok_or("source trait readiness lacks its actual member inventory")?;
        self.associated_row(&facts.types, owner, schema, members, steps)?;
        let header = facts
            .generics
            .traits
            .as_deref()
            .and_then(|contracts| contracts.header(ItemId(definition.0)))
            .ok_or("source trait readiness lacks its installed canonical input contract")?;
        header.inputs.require_catalog(catalog, definition)?;
        let rows = self.descriptor(catalog)?.rows();
        let Some(s::HeaderRef::Trait(index)) = rows.header(row)? else {
            return Err("source trait readiness changed its actual header kind");
        };
        let raw = &rows.traits[index as usize];
        let full = self
            .trait_inputs
            .get(index as usize)
            .and_then(Option::as_deref)
            .ok_or("source trait readiness lacks its complete remapped inputs")?;
        let expected = full
            .get(..raw.canonical_inputs as usize)
            .ok_or("source trait readiness truncated its canonical input prefix")?;
        let inputs = header.inputs.view();
        if header.self_type != schema.self_type || inputs.len() != expected.len() {
            return Err("source trait readiness changed its actual Self or canonical prefix");
        }
        for (actual, expected) in inputs.iter().zip(expected) {
            *steps = steps.saturating_add(1);
            if actual.source != expected.source || actual.value != expected.value {
                return Err("source trait readiness changed a remapped canonical predicate");
            }
        }
        Self::scope_ready(facts, definition)
    }

    pub(super) fn function_ready(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        headers: &super::super::Headers,
        definition: DefId,
        steps: &mut usize,
    ) -> Result<(), &'static str> {
        let header = headers
            .get(definition)
            .ok_or("source function readiness lacks its actual canonical header")?;
        // Readiness borrows declaration identity. The original-demand owner
        // alone constructs and publishes its defining environment.
        facts
            .declaration_header(definition)?
            .ok_or("source function readiness lacks its actual declaration header")?;
        if !self.function(catalog, definition, header.body, header.universals)? {
            return Err("source function readiness changed its actual defining artifact");
        }
        let id = catalog.declaration(definition)?;
        let (_, row, _) = catalog.declaration_coordinate(id)?;
        let rows = self.descriptor(catalog)?.rows();
        let Some(s::HeaderRef::Function(index)) = rows.header(row)? else {
            return Err("source function readiness changed its actual header kind");
        };
        let raw = &rows.functions[index as usize];
        self.require_signature(
            catalog,
            &facts.types,
            SignaturePort {
                owner: row,
                kind: s::BinderKind::OriginalFunction,
                raw: raw.original,
            },
            header.signature,
            steps,
        )?;
        self.require_signature(
            catalog,
            &facts.types,
            SignaturePort {
                owner: row,
                kind: s::BinderKind::PublicFunction,
                raw: raw.callable,
            },
            header.callable,
            steps,
        )?;
        let scheme = facts
            .lifetimes
            .functions
            .get(&definition)
            .ok_or("source function readiness omitted its actual lifetime scheme")?;
        self.require_method_regions(catalog, definition, scheme, steps)?;
        Self::environment_ready(facts, definition, header, raw, rows)?;
        Self::scope_ready(facts, definition)
    }

    pub(in crate::sema::crates::typed_headers) fn require_method_environment(
        &self,
        catalog: &Catalog,
        facts: &Declarations,
        definition: DefId,
        header: &super::super::Header,
        steps: &mut usize,
    ) -> Result<(), &'static str> {
        *steps = steps.saturating_add(9);
        self.require_store(&facts.types)?;
        let descriptor = self.descriptor(catalog)?;
        let declaration = catalog.declaration(definition)?;
        catalog.validate_declaration(
            declaration,
            definition,
            crate::resolve::model::DefKind::Function,
        )?;
        let (owner, row, _) = catalog.declaration_coordinate(declaration)?;
        if owner != descriptor.identity()
            || header.declaration
                != crate::resolve::body_origin::DeclarationOrigin::Imported(declaration)
            || !self.function(catalog, definition, header.body, header.universals)?
        {
            return Err("imported method environment changed its actual declaration/body owner");
        }
        let rows = descriptor.rows();
        let Some(s::HeaderRef::Function(index)) = rows.header(row)? else {
            return Err("imported method environment lacks its actual function row");
        };
        Self::environment_ready(
            facts,
            definition,
            header,
            &rows.functions[index as usize],
            rows,
        )
    }

    fn environment_ready(
        facts: &Declarations,
        definition: DefId,
        header: &super::super::Header,
        raw: &s::FunctionHeader,
        rows: s::ValidatedView<'_>,
    ) -> Result<(), &'static str> {
        let environment = facts
            .generics
            .environments
            .get(&definition)
            .ok_or("source function readiness omitted its actual declaration environment")?;
        if header.environment.is_none()
            && rows.descriptor().profile().original_domains()
            && let Some(body) = raw.body.authored()
            && rows
                .body_inputs
                .get(rows.original_index(body)?)
                .is_some_and(|input| {
                    input.body == body
                        && input.frame == raw.original.binder
                        && matches!(
                            input.environment,
                            s::EnvironmentOrigin::Contract
                                | s::EnvironmentOrigin::ConstTraitDefault { .. }
                        )
                })
        {
            // This query exposes declaration facts only. The v9 original port
            // separately requires its recorded domain and exact defining Arc.
            return Ok(());
        }
        let defining = header
            .environment
            .as_ref()
            .ok_or("source method requires its actual pending defining environment")?;
        match raw.body {
            s::FunctionBody::Absent if !std::sync::Arc::ptr_eq(environment, defining) => {
                return Err("required source method changed its actual declaration environment");
            }
            s::FunctionBody::Original(body)
            | s::FunctionBody::GeneratedAsync(body)
            | s::FunctionBody::GeneratedResumable { body, .. } => {
                let input = rows
                    .body_inputs
                    .get(rows.original_index(body)?)
                    .filter(|input| input.body == body)
                    .ok_or("source function readiness omitted its actual original input owner")?;
                match input.environment {
                    s::EnvironmentOrigin::Declaration(owner) if owner == raw.declaration => {
                        if !std::sync::Arc::ptr_eq(environment, defining) {
                            return Err(
                                "source function changed its actual declaration environment",
                            );
                        }
                    }
                    s::EnvironmentOrigin::Contract
                    | s::EnvironmentOrigin::ConstTraitDefault { .. }
                        if !std::sync::Arc::ptr_eq(environment, defining) => {}
                    _ => {
                        return Err(
                            "source function changed its actual original environment provenance",
                        );
                    }
                }
            }
            s::FunctionBody::CompilerOperation(_)
                if !std::sync::Arc::ptr_eq(environment, defining) =>
            {
                return Err("compiler operation changed its actual declaration environment");
            }
            s::FunctionBody::CompilerOperation(_)
            | s::FunctionBody::Absent
            | s::FunctionBody::Intrinsic(_) => {}
        }
        Ok(())
    }

    fn scope_ready(facts: &Declarations, definition: DefId) -> Result<(), &'static str> {
        if !facts.generics.parameters.contains_key(&definition)
            || !facts.generics.environments.contains_key(&definition)
        {
            return Err("source readiness omitted its actual full formal/input scope");
        }
        Ok(())
    }
}
