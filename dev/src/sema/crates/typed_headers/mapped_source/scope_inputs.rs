//! Full declaration assumptions share their existing typed input owners.
use super::{Catalog, DefId, Graph, s, slot_bindings};
use crate::sema::declaration_inputs::Input;
use std::sync::Arc;

impl Graph {
    pub(in crate::sema::crates::typed_headers) fn require_input_parent(
        &self,
        catalog: &Catalog,
        generics: &crate::sema::generics::Generics,
        definition: DefId,
    ) -> Result<(), &'static str> {
        let descriptor = self.descriptor(catalog)?;
        let Some(id) = catalog.declaration_if_imported(definition)? else {
            return Ok(());
        };
        let (owner, row, _) = catalog.declaration_coordinate(id)?;
        if owner != descriptor.identity() {
            return Ok(());
        }
        let rows = descriptor.rows();
        let raw = rows
            .declarations
            .get(row.0 as usize)
            .ok_or("source input scope is outside its actual declaration table")?;
        catalog.validate_declaration(id, definition, slot_bindings::kind(raw.definition.kind))?;
        let actual = generics.parents.get(&definition).copied();
        let parent = match rows.header(row)? {
            Some(s::HeaderRef::Function(index)) => {
                let function = &rows.functions[index as usize];
                if let Some(lexical) = function.lexical_generated_parent(&rows.declarations) {
                    let enclosing = catalog.definition_at(owner, lexical)?;
                    generics
                        .parameters_in_scope(enclosing)
                        .next()
                        .map(|_| lexical)
                } else {
                    function.parent
                }
            }
            Some(s::HeaderRef::AssociatedType(index)) => {
                Some(rows.associated_types[index as usize].parent)
            }
            Some(s::HeaderRef::Trait(index)) => Some(rows.traits[index as usize].self_definition),
            Some(s::HeaderRef::TraitAlias(index)) => {
                Some(rows.trait_aliases()[index as usize].self_definition)
            }
            Some(s::HeaderRef::Constant(index))
                if !rows.constants()[index as usize].body.evaluated()
                    && (actual.is_some() || !legacy_range_bound(rows, row))
                    && raw
                        .definition
                        .parent
                        .and_then(|parent| rows.declarations.get(parent.0 as usize))
                        .is_some_and(|parent| {
                            matches!(
                                parent.definition.kind,
                                s::DefinitionKind::Trait | s::DefinitionKind::SelfType
                            )
                        }) =>
            {
                raw.definition.parent
            }
            // A called constructor, like a local one, owns no generic scope:
            // its enum's or struct's premises arrive through that type's own
            // inputs. A free constant inherits no generics, even inside a
            // generic function.
            Some(
                s::HeaderRef::Implementation(_)
                | s::HeaderRef::Nominal(_)
                | s::HeaderRef::Variant(_)
                | s::HeaderRef::Constructor(_)
                | s::HeaderRef::Static(_)
                | s::HeaderRef::TypeAlias(_)
                | s::HeaderRef::Constant(_),
            ) => None,
            Some(s::HeaderRef::AssociatedDefinition(_)) => raw.definition.parent,
            None if raw.definition.kind == s::DefinitionKind::SelfType => None,
            None => return Ok(()),
        };
        let expected = parent
            .map(|parent| catalog.definition_at(owner, parent))
            .transpose()?;
        if actual != expected {
            return Err("source declaration inputs changed their actual parent scope");
        }
        Ok(())
    }

    pub(in crate::sema::crates::typed_headers) fn finish_inputs(
        &mut self,
        nominals: Vec<Option<Arc<[Input]>>>,
        traits: Vec<Option<Arc<[Input]>>>,
        implementations: Vec<Option<Arc<[Input]>>>,
        associated: Vec<Option<Arc<[Input]>>>,
        trait_aliases: Vec<Option<Arc<[Input]>>>,
    ) -> Result<(), &'static str> {
        let rows = self.descriptor(&self.origins)?.rows();
        if !self.associated_inputs.is_empty()
            || associated.len() != rows.associated_types.len()
            || associated.iter().any(Option::is_none)
            || !self.nominal_inputs.is_empty()
            || rows.nominals.len() != nominals.len()
            || nominals.iter().any(Option::is_none)
            || !self.trait_inputs.is_empty()
            || !self.impl_inputs.is_empty()
            || rows.traits.len() != traits.len()
            || rows.implementations.len() != implementations.len()
            || traits.iter().chain(&implementations).any(Option::is_none)
            || !self.trait_alias_inputs.is_empty()
            || trait_aliases.len() != rows.trait_aliases().len()
            || trait_aliases.iter().any(Option::is_none)
        {
            return Err("source full declaration inputs have missing or duplicate typed ownership");
        }
        self.associated_inputs = associated;
        self.nominal_inputs = nominals;
        self.trait_inputs = traits;
        self.trait_alias_inputs = trait_aliases;
        self.impl_inputs = implementations;
        Ok(())
    }

    pub(in crate::sema::crates::typed_headers) fn declaration_inputs(
        &self,
        catalog: &Catalog,
        definition: DefId,
        declared: bool,
    ) -> Result<Option<&[Input]>, &'static str> {
        let descriptor = self.descriptor(catalog)?;
        let Some(id) = catalog.declaration_if_imported(definition)? else {
            return Ok(None);
        };
        let (owner, row, _) = catalog.declaration_coordinate(id)?;
        if owner != descriptor.identity() {
            return Ok(None);
        }
        let rows = descriptor.rows();
        let raw = rows
            .declarations
            .get(row.0 as usize)
            .ok_or("source input declaration is outside its actual owner table")?;
        catalog.validate_declaration(id, definition, slot_bindings::kind(raw.definition.kind))?;
        let (inputs, prefix) = match rows.header(row)? {
            Some(s::HeaderRef::AssociatedType(index)) => (
                self.associated_inputs.get(index as usize),
                rows.associated_types[index as usize].declared_inputs,
            ),
            Some(s::HeaderRef::Nominal(index)) => (
                self.nominal_inputs.get(index as usize),
                rows.nominals[index as usize].declared_inputs,
            ),
            Some(s::HeaderRef::Trait(index)) => (
                self.trait_inputs.get(index as usize),
                rows.traits[index as usize].declared_inputs,
            ),
            Some(s::HeaderRef::TraitAlias(index)) => {
                let range = rows.trait_aliases()[index as usize].inputs;
                (
                    self.trait_alias_inputs.get(index as usize),
                    range.end - range.start,
                )
            }
            Some(s::HeaderRef::Implementation(index)) => (
                self.impl_inputs.get(index as usize),
                rows.implementations[index as usize].declared_inputs,
            ),
            Some(s::HeaderRef::Function(_)) => {
                return Err(
                    "source function omitted its actual canonical input/header installation",
                );
            }
            // An implementation's result definition, a variant or struct
            // constructor and a free constant declare no inputs of their own.
            Some(
                s::HeaderRef::AssociatedDefinition(_)
                | s::HeaderRef::Variant(_)
                | s::HeaderRef::Constructor(_)
                | s::HeaderRef::Static(_)
                | s::HeaderRef::TypeAlias(_)
                | s::HeaderRef::Constant(_),
            ) => {
                return Ok(Some(&[]));
            }
            None if raw.definition.kind == s::DefinitionKind::SelfType => {
                let parent = raw
                    .definition
                    .parent
                    .ok_or("source Self inputs lack their actual trait owner")?;
                let Some(s::HeaderRef::Trait(index)) = rows.header(parent)? else {
                    return Err("source Self inputs lack their actual trait header");
                };
                if rows.traits[index as usize].self_definition != row {
                    return Err("source Self input scope changed its actual trait owner");
                }
                return Ok(Some(&[]));
            }
            None => return Ok(None),
        };
        let inputs = inputs
            .and_then(Option::as_deref)
            .ok_or("source declaration omitted its actual full canonical input remap")?;
        Ok(Some(if declared {
            inputs
                .get(..prefix as usize)
                .ok_or("source declaration truncated its actual declared prefix")?
        } else {
            inputs
        }))
    }
}

fn legacy_range_bound(
    rows: s::ValidatedView<'_>,
    row: crate::support::crates::owner_catalog::DeclarationRef,
) -> bool {
    use crate::support::bindings::LangItem;
    rows.roles.iter().any(|binding| {
        matches!(binding.role, LangItem::RangeMin | LangItem::RangeMax)
            && binding.declaration
                == (s::DeclarationAddress {
                    artifact: s::ArtifactRef(0),
                    declaration: row,
                })
    })
}
