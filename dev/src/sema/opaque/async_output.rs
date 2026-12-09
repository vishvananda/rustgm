//! Authored async bodies retain their own checked output, separate from future storage.
use crate::{
    resolve::{
        expansion::Report,
        model::{DefId, DefKind},
        package::Error,
        unit::NodeKey,
    },
    sema::model::{Declarations, Function},
    syntax::{
        ast::{BlockFlavor, Kind as Syntax},
        item::ItemKind,
    },
    types::{
        GenericArgs, ItemId, Kind, TypeId, copy, opaque,
        parameters::{
            clauses::Clause,
            predicates::{Bound, Predicate},
        },
        projection, traits,
    },
};

impl Declarations {
    pub(crate) fn authored_async_block_constructor(
        &self,
        definition: DefId,
    ) -> Result<bool, &'static str> {
        if !self.has_async_blocks() {
            return Ok(false);
        }
        let Some(function) = self
            .function_indices
            .get(&definition)
            .and_then(|&index| self.functions.get(index))
        else {
            return Ok(false);
        };
        Ok(function.definition == definition
            && function.body == Some(function.node)
            && self
                .async_block(function.node)
                .is_some_and(|block| block.owner == definition)
            && self.authored_async_body(function)?.is_some())
    }

    pub(in crate::sema) fn bind_authored_future(
        &mut self,
        report: &Report,
        source: NodeKey,
        owner: DefId,
        captures: GenericArgs,
        output: TypeId,
        (future, member): (DefId, DefId),
    ) -> Result<TypeId, Error> {
        let application = self.bind_generated_result(
            report,
            source,
            owner,
            captures,
            super::GeneratedResult {
                trait_: future,
                arguments: GenericArgs::EMPTY,
                associated: &[(member, output)],
                marker: None,
            },
        )?;
        self.opaques.body_results.insert(owner, output);
        Ok(application)
    }

    pub(in crate::sema) fn bind_generated_result(
        &mut self,
        report: &Report,
        source: NodeKey,
        owner: DefId,
        captures: GenericArgs,
        contract: super::GeneratedResult<'_>,
    ) -> Result<TypeId, Error> {
        let error = |message| Self::error(report, source, message);
        let id = self
            .types
            .declare_opaque(opaque::Declaration {
                trait_result: self.associated.trait_owner(owner).is_some(),
                sized: true,
                copies: copy::Properties::default(),
            })
            .map_err(error)?;
        let application = self
            .types
            .intern(Kind::Opaque(id, captures))
            .map_err(error)?;
        let trait_application = self
            .types
            .intern_trait_application(traits::Application {
                item: ItemId(contract.trait_.0),
                arguments: contract.arguments,
            })
            .map_err(error)?;
        let mut bounds = Vec::with_capacity(
            1 + contract.associated.len() + usize::from(contract.marker.is_some()),
        );
        bounds.push(Clause::Predicate(Predicate {
            ty: application,
            bound: Bound::Trait(trait_application),
        }));
        for &(member, output) in contract.associated {
            let projection = self
                .types
                .intern(Kind::Projection(projection::Application {
                    item: ItemId(member.0),
                    subject: application,
                    trait_application,
                    arguments: GenericArgs::EMPTY,
                }))
                .map_err(error)?;
            bounds.push(Clause::Predicate(Predicate {
                ty: projection,
                bound: Bound::ProjectionEqual(output),
            }));
        }
        if let Some(marker) = contract.marker {
            let marker = self
                .types
                .intern_trait_application(traits::Application {
                    item: ItemId(marker.0),
                    arguments: GenericArgs::EMPTY,
                })
                .map_err(error)?;
            bounds.push(Clause::Predicate(Predicate {
                ty: application,
                bound: Bound::Trait(marker),
            }));
        }
        self.opaques.owners.entry(owner).or_default().push(id);
        self.opaques.declarations.insert(
            id,
            super::Declaration {
                owner,
                origin: source.into(),
                application,
                bounds,
                hidden: None,
                inferred: None,
                free_regions: Vec::new(),
            },
        );
        Ok(application)
    }

    /// Authenticate the original function flag before reading its declared body output.
    /// Ordinary return-position impl Trait continues to infer its own hidden result.
    pub(crate) fn async_body_output(
        &self,
        report: &Report,
        function: &Function,
    ) -> Result<Option<TypeId>, Error> {
        let error = |message| Self::error(report, function.node, message);
        let definition = report
            .resolution
            .definitions
            .get(function.definition.0 as usize)
            .ok_or_else(|| error("function output lost its declaration identity"))?;
        // Canonical library callables retain a diagnostic site, not an authored
        // function node. Only the actual declaration can authorize async syntax.
        let Some(source) = definition.node else {
            return Ok(None);
        };
        if source != function.node {
            return Err(error("function output changed its source declaration"));
        }
        let ast = &report.package.unit(function.node.file).configured.ast;
        let asynchronous = match ast.node(function.node.node).kind {
            Syntax::Item(index) => {
                let ItemKind::Function { flags, .. } = ast.items[index as usize].kind else {
                    return Err(error("function output has a different actual source owner"));
                };
                flags.asynchronous
            }
            Syntax::Block {
                flavor: BlockFlavor::Async | BlockFlavor::AsyncMove,
                ..
            } if definition.kind == DefKind::AsyncBlock
                && function.body == Some(source)
                && report.resolution.scopes[definition.scope.0 as usize].declaration
                    == crate::resolve::model::ScopeDeclaration::AsyncBlock(function.definition) =>
            {
                true
            }
            Syntax::Closure {
                asynchronous: true, ..
            } if definition.kind == DefKind::AsyncBlock
                && report
                    .resolution
                    .async_closure_owners(definition.scope)
                    .is_some_and(|(deferred, by_move)| {
                        function.definition == deferred || function.definition == by_move
                    })
                && self.lending_constructor(function).is_some() =>
            {
                true
            }
            _ => return Err(error("function output lost its source declaration")),
        };
        if !asynchronous {
            return Ok(None);
        }
        let Some(Kind::Function { result, .. }) = self.types.kind(function.signature) else {
            return Err(error("async function lacks its actual signature"));
        };
        let Some(Kind::Opaque(id, _)) = self.types.kind(result) else {
            return Err(error("async function lacks its genuine future identity"));
        };
        if self
            .opaques
            .declarations
            .get(&id)
            .is_none_or(|declaration| {
                declaration.owner != function.definition
                    || declaration.origin.source() != Some(function.node)
            })
        {
            return Err(error("async future belongs to another source function"));
        }
        self.opaques
            .body_results
            .get(&function.definition)
            .copied()
            .map(Some)
            .ok_or_else(|| error("async function lacks its authored body output"))
    }
}
