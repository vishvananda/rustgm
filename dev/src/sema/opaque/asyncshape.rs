//! Authored storage shape is published only after the original body has been typed.
use crate::{
    resolve::{
        body_origin::{BodyOrigin, DeclarationOrigin},
        expansion::Report,
        model::DefId,
        package::Error,
    },
    sema::model::{Declarations, Function},
    types::{Kind, TypeId, opaque::OpaqueId},
};

pub(crate) struct AuthoredBody {
    pub identity: OpaqueId,
    pub future: TypeId,
    pub signature: TypeId,
    pub output: TypeId,
    pub origin: BodyOrigin,
    declaration: DeclarationOrigin,
    constructor: TypeId,
}

impl Declarations {
    /// Rebuild storage shape inputs from the two authenticated imported signatures.
    pub(in crate::sema) fn register_imported_async(
        &mut self,
        owner: DefId,
        origin: DeclarationOrigin,
        constructor: TypeId,
        body_signature: TypeId,
        has_await: bool,
    ) -> Result<(), &'static str> {
        use crate::types::parameters::{clauses::Clause, predicates::Bound};

        let Some(Kind::Function {
            result: application,
            ..
        }) = self.types.kind(constructor)
        else {
            return Err("imported async constructor lost its actual signature");
        };
        let Some(Kind::Opaque(identity, arguments)) = self.types.kind(application) else {
            return Err("imported async constructor lost its actual opaque result");
        };
        let Some(Kind::Function {
            result: body_output,
            ..
        }) = self.types.kind(body_signature)
        else {
            return Err("imported async original lost its actual output signature");
        };
        let declaration = self
            .opaques
            .declarations
            .get(&identity)
            .filter(|declaration| {
                declaration.owner == owner
                    && declaration.origin == origin
                    && declaration.application == application
            })
            .ok_or("imported async constructor changed its actual opaque owner")?;
        let [_, Clause::Predicate(output)] = declaration.bounds.as_slice() else {
            return Err("imported async constructor omitted its Output equality");
        };
        let Bound::ProjectionEqual(output) = output.bound else {
            return Err("imported async constructor changed its Output equality");
        };
        self.types.declare_future_shape(
            identity,
            application,
            constructor,
            output,
            body_output,
            has_await,
        )?;
        if self
            .types
            .authored_future_template(identity)?
            .is_none_or(|(_, _, rebuilt, _)| rebuilt != body_signature)
        {
            return Err("imported async constructor changed its actual deferred signature");
        }
        self.types.intern(Kind::Future {
            identity,
            arguments,
        })?;
        self.opaques.body_results.insert(owner, body_output);
        Ok(())
    }

    /// Called only after the actual `AsyncBody`'s complete region and loan proof.
    /// Closing/waking remains in the existing opaque publisher; this is no CFG permit.
    pub(crate) fn infer_checked_async_future(
        &mut self,
        owner: crate::resolve::model::DefId,
        arena: &crate::types::arena::Identity,
    ) -> Result<(), &'static str> {
        if !self.types.has_identity(arena) {
            return Err("checked async publication belongs to another actual type store");
        }
        let Some(body) = self.authored_async_family(owner)? else {
            return Err("checked async publication requires its actual authored body");
        };
        let declaration = self
            .opaques
            .declarations
            .get_mut(&body.identity)
            .ok_or("checked async publication lost its actual opaque owner")?;
        if declaration
            .inferred
            .is_some_and(|previous| previous != body.future)
            || declaration
                .hidden
                .is_some_and(|previous| previous != body.future)
            || !declaration.free_regions.is_empty()
        {
            return Err("checked async publication changed its actual future representation");
        }
        declaration.inferred = Some(body.future);
        Ok(())
    }
    /// Current checked defining publication; this is never a selected body permit.
    pub(crate) fn checked_future_definition(
        &self,
        future: TypeId,
    ) -> Result<crate::resolve::model::DefId, &'static str> {
        Ok(self.checked_future_origin(future)?.0)
    }

    pub(crate) fn checked_future_origin(
        &self,
        future: TypeId,
    ) -> Result<(DefId, BodyOrigin), &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.types.kind(future)
        else {
            return Err("checked future application requires its genuine type identity");
        };
        let declaration = self
            .opaques
            .declarations
            .get(&identity)
            .ok_or("checked future application lost its actual opaque owner")?;
        declaration.require_current(self, identity)?;
        let actual = self
            .authored_async_family(declaration.owner)?
            .ok_or("checked future application has no genuine authored template")?;
        self.types.future_application(identity, arguments)?;
        if actual.identity != identity
            || declaration.hidden != Some(actual.future)
            || declaration.inferred != Some(actual.future)
        {
            return Err("future application requires its checked defining publication");
        }
        Ok((declaration.owner, actual.origin))
    }
    /// Type/owner identity only; a caller still needs the actual checked template.
    pub(crate) fn authored_async_body(
        &self,
        function: &Function,
    ) -> Result<Option<AuthoredBody>, &'static str> {
        let Some(body) = self.authored_async_family(function.definition)? else {
            return Ok(None);
        };
        if body.origin.source() != function.body
            || body.declaration.source() != Some(function.node)
            || body.constructor != function.signature
        {
            return Err("async body changed its actual source function");
        }
        Ok(Some(body))
    }

    /// Authenticate the authored family through its canonical callable header.
    pub(crate) fn authored_async_family(
        &self,
        owner: DefId,
    ) -> Result<Option<AuthoredBody>, &'static str> {
        let Some(&identity) = self.opaques.owners.get(&owner).and_then(|ids| ids.last()) else {
            return Ok(None);
        };
        let Some((application, constructor, signature, declared_output)) =
            self.types.authored_future_template(identity)?
        else {
            return Ok(None);
        };
        let header = self
            .declaration_header(owner)?
            .ok_or("async body lost its actual callable header")?;
        let declared_constructor = match header.declaration {
            DeclarationOrigin::Source(_) => header.signature,
            DeclarationOrigin::Imported(_) => self
                .crates
                .as_deref()
                .and_then(|linkage| linkage.original_callable(owner))
                .map(|(callable, _)| callable)
                .ok_or("imported async body lost its actual public callable")?,
        };
        let Some(Kind::Function { result, .. }) = self.types.kind(declared_constructor) else {
            return Err("async body lost its actual constructor signature");
        };
        let Some(Kind::Opaque(actual, arguments)) = self.types.kind(result) else {
            return Err("async body lost its actual opaque result");
        };
        let declaration = self
            .opaques
            .declarations
            .get(&identity)
            .ok_or("async body lost its actual opaque declaration")?;
        declaration.require_current(self, identity)?;
        let catalog = self
            .source_bindings
            .as_deref()
            .ok_or("deferred source body lost its actual declaration catalog")?;
        let future_role = catalog
            .role(crate::support::bindings::LangItem::Future)?
            .ok_or("deferred source body lost its actual Future declaration")?;
        let output_role = catalog
            .role(crate::support::bindings::LangItem::FutureOutput)?
            .ok_or("deferred source body lost its actual Output declaration")?;
        super::check_future_contract(
            &self.types,
            declaration,
            declared_output,
            future_role.definition,
            output_role.definition,
        )?;
        let origin = header
            .body
            .ok_or("async body lost its actual defining body")?;
        let Some(Kind::Function { result: output, .. }) = self.types.kind(signature) else {
            return Err("async body lost its actual internal Output signature");
        };
        let typed_owner = match (header.declaration, origin) {
            (DeclarationOrigin::Source(_), BodyOrigin::Source(_)) => {
                self.typed_function_bodies.contains(&owner)
            }
            (DeclarationOrigin::Imported(_), BodyOrigin::Imported(_)) => {
                self.crates
                    .as_deref()
                    .and_then(crate::sema::crates::Linkage::origin_catalog)
                    .ok_or("imported async family lacks its actual ownership catalog")?
                    .validate_async_origin(owner, origin)?;
                header.signature == signature
            }
            _ => false,
        };
        if actual != identity
            || application != result
            || declaration.application != result
            || declaration.owner != owner
            || declaration.origin != header.declaration
            || !typed_owner
            || declared_constructor != constructor
            || self.opaques.body_results.get(&owner) != Some(&output)
        {
            return Err("async body changed its actual owner, ordinal, body or capture contract");
        }
        let future = self
            .types
            .find_kind(Kind::Future {
                identity,
                arguments,
            })
            .ok_or("async body lost its actual canonical future application")?;
        Ok(Some(AuthoredBody {
            identity,
            future,
            signature,
            output,
            origin,
            declaration: header.declaration,
            constructor,
        }))
    }
    pub(crate) fn prepare_authored_future_shape(
        &mut self,
        report: &Report,
        function: &Function,
        has_await: impl FnOnce() -> bool,
    ) -> Result<(), Error> {
        if self.compiler_async_drop_owner(function.definition) {
            // The compiler recipe is prepared only by its own native pipeline.
            return Ok(());
        }
        self.prepare_source_future_shape(report, function, has_await)
    }

    pub(crate) fn compiler_async_drop_owner(&self, owner: DefId) -> bool {
        self.source_bindings
            .as_deref()
            .and_then(|catalog| {
                catalog.language(crate::support::bindings::LangItem::AsyncDropInPlace)
            })
            .is_some_and(|declaration| declaration.definition == owner)
    }

    pub(crate) fn prepare_compiler_async_drop_shape(
        &mut self,
        report: &Report,
        owner: DefId,
    ) -> Result<(), Error> {
        let recipe = crate::sema::compiler_items::async_operation_recipe(report, self, owner)?
            .ok_or_else(|| {
                Error::unlocated("generated async drop lost its actual source recipe")
            })?;
        let (function, opaque) = (*recipe.function, recipe.opaque);
        self.prepare_source_future_shape(report, &function, || false)?;
        self.types
            .defer_compiler_capture_frame(opaque)
            .map_err(|message| report.body_error(function.node, message))?;
        let operation = if self.destructors.async_implementations().next().is_some() {
            crate::sema::compiler_items::async_cleanup::operation(report, self)?
        } else {
            None
        };
        let synchronous =
            crate::sema::compiler_items::select_async_drop_sync(self, owner, function.signature)
                .map_err(|message| report.body_error(function.node, message))?;
        if self
            .source_bindings
            .as_deref()
            .is_some_and(|catalog| catalog.async_destruction().is_none())
        {
            self.charge_caller_inputs(
                1,
                crate::sema::compiler_items::Catalog::async_registration_bytes(),
            )
            .map_err(|message| report.body_error(function.node, message))?;
        }
        let catalog = self.source_bindings.as_deref_mut().ok_or_else(|| {
            report.body_error(
                function.node,
                "compiler async cleanup lost its actual catalog",
            )
        })?;
        catalog
            .compiler_async_drop_contract(operation, synchronous)
            .map_err(|message| report.body_error(function.node, message))
    }

    fn prepare_source_future_shape(
        &mut self,
        report: &Report,
        function: &Function,
        has_await: impl FnOnce() -> bool,
    ) -> Result<(), Error> {
        let Some(body_output) = self.async_body_output(report, function)? else {
            return Ok(());
        };
        if function.body.is_none() {
            return Ok(());
        }
        let error = |message| report.body_error(function.node, message);
        if !self.typed_function_bodies.contains(&function.definition) {
            return Err(error(
                "future shape requires its actual completed body typing",
            ));
        }
        let Some(Kind::Function { result, .. }) = self.types.kind(function.signature) else {
            return Err(error("future shape lost its actual public signature"));
        };
        let Some(Kind::Opaque(identity, arguments)) = self.types.kind(result) else {
            return Err(error("future shape lost its actual opaque application"));
        };
        let declaration = self
            .opaques
            .declarations
            .get(&identity)
            .ok_or_else(|| error("future shape lost its actual defining owner"))?;
        declaration.require_current(self, identity).map_err(error)?;
        if declaration.owner != function.definition
            || declaration.application != result
            || declaration.origin.source() != Some(function.node)
        {
            return Err(error("future shape changed its actual source ownership"));
        }
        let [
            _,
            crate::types::parameters::clauses::Clause::Predicate(equality),
        ] = declaration.bounds.as_slice()
        else {
            return Err(error(
                "future shape lost its actual declared Output equality",
            ));
        };
        let crate::types::parameters::predicates::Bound::ProjectionEqual(output) = equality.bound
        else {
            return Err(error("future shape lost its actual declared Output result"));
        };
        let (future, member) =
            super::super::compiler_items::resumable::signature_roles(report, self)?;
        super::check_future_contract(&self.types, declaration, output, future, member)
            .map_err(error)?;
        self.types
            .declare_future_shape(
                identity,
                result,
                function.signature,
                output,
                body_output,
                has_await(),
            )
            .map_err(error)?;
        self.types
            .intern(Kind::Future {
                identity,
                arguments,
            })
            .map_err(error)?;
        Ok(())
    }
}
