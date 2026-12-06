//! Request/value/site coverage is exact; closed signature sharing grants no proof.
use super::{Context, DomainIndex, HeaderRef, Work, g, s};
use crate::support::crates::Scalar;

impl DomainIndex<'_, '_> {
    pub(in super::super) fn calls(
        &mut self,
        context: Context,
        original: &s::Original,
        work: &mut Work,
        conversions: bool,
    ) -> Result<(), &'static str> {
        let scratch = original
            .values
            .len()
            .saturating_mul(2 * size_of::<Option<u32>>());
        self.scratch(scratch, work)?;
        work.charge(original.values.len().saturating_mul(2))?;
        let mut evaluated = vec![None; original.values.len()];
        let mut requested = vec![None; original.values.len()];
        for statement in &original.statements {
            Self::site(original, statement.site, work)?;
            if let s::Action::Evaluate(value) = statement.action {
                let actual = original
                    .values
                    .get(value as usize)
                    .ok_or("source evaluated value is unknown")?;
                if matches!(
                    actual.kind,
                    s::ValueKind::Call { .. } | s::ValueKind::PointerCall { .. }
                ) && evaluated[value as usize].replace(statement.site).is_some()
                {
                    return Err("source Call has duplicate actual evaluation ownership");
                }
            }
        }
        for (index, request) in original.calls.iter().enumerate() {
            Self::site(original, request.site, work)?;
            let value = original
                .values
                .get(request.value as usize)
                .ok_or("source request value is unknown")?;
            let s::ValueKind::Call {
                signature,
                callee,
                arguments,
            } = value.kind
            else {
                return Err("source request does not belong to a Call value");
            };
            if requested[request.value as usize]
                .replace(u32::try_from(index).map_err(|_| "source Call request index overflow")?)
                .is_some()
                || evaluated[request.value as usize] != Some(request.site)
                || signature != request.signature
                || request.effect != original.context.request()
            {
                return Err(
                    "source request changed its exact value/site/signature/effect ownership",
                );
            }
            self.call(
                context,
                original,
                request,
                (callee, arguments),
                work,
                conversions,
            )?;
        }
        for (index, value) in original.values.iter().enumerate() {
            work.charge(1)?;
            match value.kind {
                s::ValueKind::Call { .. } if requested[index].is_none() => {
                    return Err("source Call has no complete retained request");
                }
                s::ValueKind::PointerCall {
                    signature,
                    callee,
                    arguments,
                    safety,
                } => self.pointer_call(original, (signature, callee), arguments, safety, work)?,
                _ => {}
            }
        }
        Ok(())
    }
    /// A call's signature frame is its own call site's or a function's closed
    /// callable type. A nominal field's closed frame never types a call.
    fn signature_frame(
        &self,
        original: &s::Original,
        frame: &s::Binder,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        match frame.kind {
            s::BinderKind::CallSignature { body, .. } if body == original.body => Ok(()),
            s::BinderKind::CallableType
                if frame.parent.is_none()
                    && matches!(
                        self.headers.header(frame.owner, work)?,
                        Some(HeaderRef::Function(_) | HeaderRef::Constant(_))
                            if self.declaration_policies
                    ) =>
            {
                Ok(())
            }
            s::BinderKind::CallableType
                if frame.parent.is_none()
                    && matches!(
                        self.headers.header(frame.owner, work)?,
                        Some(HeaderRef::Function(_))
                    ) =>
            {
                Ok(())
            }
            _ => Err("source Call signature belongs to another actual original context"),
        }
    }
    /// Version thirteen: a call through a fn pointer selects no target. Its
    /// signature is its callee's closed pointer type, it runs only in a runtime
    /// original, and its lexical safety follows a direct call's rule.
    fn pointer_call(
        &self,
        original: &s::Original,
        (signature, callee): (g::TypeRef, u32),
        arguments: g::Range,
        safety: s::CallSafety,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let callee = original
            .values
            .get(callee as usize)
            .ok_or("source Call callee is unknown")?;
        let Some(s::Type::Function(pointer)) = rows.types.get(callee.ty.0 as usize) else {
            return Err("source pointer Call lost its fn-pointer callee");
        };
        let Some(s::Type::Function(signature)) = rows.types.get(signature.0 as usize) else {
            return Err("source pointer Call signature differs from its callee's pointer type");
        };
        let frame = &rows.binders[signature.binder.0 as usize];
        if signature.unsafe_ != pointer.unsafe_
            || frame.count != 0
            || !signature.variadic
                && signature.parameters.slice(&rows.roots)?.len()
                    != arguments.slice(&original.arguments)?.len()
        {
            return Err("source pointer Call signature differs from its callee's pointer type");
        }
        self.signature_frame(original, frame, work)?;
        if original.context != s::CallContext::Runtime {
            return Err("source pointer Call requires a runtime original context");
        }
        if signature.variadic {
            self.call_arity(original, *signature, arguments, work)?;
        }
        self.call_safety(original, (signature.unsafe_, safety), false, work)
    }
    fn declared_target_features(
        &self,
        declaration: crate::support::crates::owner_catalog::DeclarationRef,
        work: &mut Work,
    ) -> Result<Option<&s::DeclaredFeatures>, &'static str> {
        let Some(attributes) = self.attributes else {
            return Ok(None);
        };
        let Some(HeaderRef::Function(index)) = self.headers.header(declaration, work)? else {
            return Ok(None);
        };
        Ok(attributes
            .functions
            .get(index as usize)
            .and_then(s::HeaderContract::target_features))
    }
    /// A call's lexical context discharges exactly its callee's unsafety.
    /// Below version thirteen, an unsafe call inside or to an associated
    /// function needs a wider profile.
    fn call_safety(
        &self,
        original: &s::Original,
        (unsafe_, safety): (bool, s::CallSafety),
        associated: bool,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        match (unsafe_, safety) {
            (false, s::CallSafety::Safe) => Ok(()),
            (true, s::CallSafety::ExplicitUnsafeBlock | s::CallSafety::UnsafeFunction) => {
                let defining =
                    self.original_header_for_body(original.body, original.declaration, work)?;
                if !self.bodies && (associated || defining.parent().is_some()) {
                    return Err(
                        "source unsafe associated Calls require their wider actual profile",
                    );
                }
                let safe_target_caller = self
                    .declared_target_features(original.declaration, work)?
                    .is_some_and(|features| features.safe);
                if safety == s::CallSafety::UnsafeFunction
                    && (!defining.unsafe_function() || safe_target_caller)
                {
                    return Err(
                        "source unsafe-function Call changed its actual caller declaration",
                    );
                }
                Ok(())
            }
            (true, s::CallSafety::Safe) => {
                Err("source unsafe Call omitted its actual lexical context")
            }
            (false, _) => Err("source safe Call cannot claim an unsafe obligation"),
        }
    }
    fn call(
        &mut self,
        context: Context,
        original: &s::Original,
        request: &s::CallRequest,
        operands: (u32, g::Range),
        work: &mut Work,
        conversions: bool,
    ) -> Result<(), &'static str> {
        let (callee, arguments) = operands;
        let rows = self.headers.rows();
        let callee = original
            .values
            .get(callee as usize)
            .ok_or("source Call callee is unknown")?;
        // A field/local read still carries the exact function-item application;
        // keep the operand read so ownership and evaluation remain ordinary.
        if (!self.declaration_policies && callee.kind != s::ValueKind::Function(request.target))
            || rows.types.get(callee.ty.0 as usize) != Some(&s::Type::FunctionItem(request.target))
        {
            return Err("source direct Call lost its actual function/application operand");
        }
        self.function_use(context, request.target, work)?;
        let application = &rows.function_applications[request.target.0 as usize];
        let Some(s::Type::Function(signature)) = rows.types.get(request.signature.0 as usize)
        else {
            return Err("source Call request signature has a different type kind");
        };
        let frame = &rows.binders[signature.binder.0 as usize];
        self.signature_frame(original, frame, work)?;
        if application.declaration.artifact.0 != 0 {
            if !self.bootstrap_bindings
                || request.method.is_some()
                || signature.variadic
                || signature.parameters.slice(&rows.roots)?.len()
                    != arguments.slice(&original.arguments)?.len()
            {
                return Err("source dependency Call requires an actual free callable signature");
            }
            self.call_safety(original, (signature.unsafe_, request.safety), false, work)?;
            if let Some(opening) = request.opening {
                self.opening_allocations(context, original, opening.regions, work)?;
            }
            return Ok(());
        }
        if let Some(constructor) = s::Constructor::of(
            (rows.enums(), &rows.declarations),
            application.declaration.declaration,
            |row| self.headers.header(row, work),
        )? {
            // A called constructor is safe, binds no late region and selects no
            // method; its payload count is its variant's or struct's own.
            let payload = constructor
                .payload((rows.enums(), &rows.nominals, &rows.fields))?
                .len();
            if signature.unsafe_
                || signature.variadic
                || request.safety != s::CallSafety::Safe
                || request.opening.is_some()
                || request.method.is_some()
                || rows.binders[signature.binder.0 as usize].count != 0
                || signature.parameters.slice(&rows.roots)?.len() != payload
                || arguments.slice(&original.arguments)?.len() != payload
            {
                return Err("source constructor Call changed its actual payload or safety");
            }
            return Ok(());
        }
        let header = self.function(application.declaration.declaration, work)?;
        if signature.unsafe_ != header.callable.unsafe_ {
            return Err("source Call changed its actual callable safety");
        }
        let safe_target_call = self.declaration_policies
            && signature.unsafe_
            && request.safety == s::CallSafety::Safe
            && self
                .declared_target_features(original.declaration, work)?
                .is_some()
            && self
                .declared_target_features(header.declaration, work)?
                .is_some_and(|features| features.safe);
        if !safe_target_call {
            self.call_safety(
                original,
                (signature.unsafe_, request.safety),
                header.parent.is_some(),
                work,
            )?;
        }
        self.call_arity(original, *signature, arguments, work)?;
        self.opening(context, original, request, header, work)?;
        self.method(context, request, header, application, work, conversions)
    }
    fn call_arity(
        &self,
        original: &s::Original,
        signature: g::Signature,
        arguments: g::Range,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let fixed = signature.parameters.slice(&rows.roots)?.len();
        let arguments = arguments.slice(&original.arguments)?;
        if !signature.variadic && arguments.len() == fixed {
            return Ok(());
        }
        if !signature.variadic
            || arguments.len() < fixed
            || original.context != s::CallContext::Runtime
        {
            return Err("source Call argument count differs from its actual request signature");
        }
        for &operand in &arguments[fixed..] {
            work.charge(1)?;
            let ty = original
                .values
                .get(operand as usize)
                .ok_or("source variadic argument is not an actual operand")?
                .ty;
            if !matches!(
                rows.types.get(ty.0 as usize),
                Some(s::Type::Scalar(
                    Scalar::I32
                        | Scalar::I64
                        | Scalar::I128
                        | Scalar::Isize
                        | Scalar::U32
                        | Scalar::U64
                        | Scalar::U128
                        | Scalar::Usize
                        | Scalar::F64
                ))
            ) {
                return Err("source variadic argument requires its promoted scalar ABI type");
            }
        }
        Ok(())
    }
    fn opening(
        &self,
        context: Context,
        original: &s::Original,
        request: &s::CallRequest,
        target: &s::FunctionHeader,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        // Captured and early slots are supplied by the application; the
        // opening binds the callable's late-bound slots.
        if target.regions.captures > rows.binders[target.callable.binder.0 as usize].count {
            return Err("source Call target captures exceed its public frame");
        }
        let count = target
            .regions
            .late
            .end
            .checked_sub(target.regions.late.start)
            .ok_or("source Call target late slot range is invalid")?;
        match request.opening {
            None if count == 0 => Ok(()),
            Some(opening) if count > 0 && opening.binder == target.callable.binder => {
                let opened = opening.regions.slice(&original.openings)?;
                if opened.len() != count as usize {
                    return Err("source Call opening omitted actual late-bound formals");
                }
                self.opening_allocations(context, original, opening.regions, work)
            }
            _ => Err("source Call opening changed its exact target binder identity"),
        }
    }
    fn opening_allocations(
        &self,
        context: Context,
        original: &s::Original,
        range: g::Range,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        for &region in range.slice(&original.openings)? {
            self.types
                .region(self.headers, &self.binders, context, region, work)?;
            if !matches!(self.headers.rows().regions[region.0 as usize], s::Region::Variable { body, .. } if body == original.body)
            {
                return Err(
                    "source Call opening did not retain its actual fresh original allocation",
                );
            }
        }
        Ok(())
    }
    fn method(
        &mut self,
        context: Context,
        request: &s::CallRequest,
        target: &s::FunctionHeader,
        application: &s::FunctionApplication,
        work: &mut Work,
        conversions: bool,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        match (target.parent, request.method) {
            (Some(parent), Some(method)) => {
                let parent_header = self.headers.header(parent, work)?;
                if let Some(HeaderRef::Implementation(index)) = parent_header {
                    let implementation = &rows.implementations[index as usize];
                    if implementation.trait_application != Some(method) {
                        let expected = implementation
                            .trait_application
                            .and_then(|id| rows.trait_applications.get(id.0 as usize));
                        let actual = rows.trait_applications.get(method.0 as usize);
                        if !conversions
                            || !matches!((expected, actual), (Some(a), Some(b)) if a.declaration == b.declaration)
                        {
                            return Err(
                                "source selected method lost its exact implementation trait request",
                            );
                        }
                        // The input planner compares the complete caller-applied
                        // Self and trait arguments through the real target formals.
                    }
                    self.trait_use(context, method, work)?;
                    return Ok(());
                }
                let Some(HeaderRef::Trait(index)) = parent_header else {
                    return Err(
                        "source selected impl/inherent requests require complete wider transport",
                    );
                };
                self.trait_use(context, method, work)?;
                let method = &rows.trait_applications[method.0 as usize];
                let trait_ = &rows.traits[index as usize];
                let Some(s::Type::Parameter(slot)) = rows.types.get(trait_.self_type.0 as usize)
                else {
                    return Err("source method has no actual trait Self slot");
                };
                let position =
                    self.headers
                        .scopes()
                        .type_argument_position(target.scope, *slot, work)?;
                let regions = (target.regions.captures as usize)
                    .saturating_add(target.regions.early.slice(&rows.region_slots)?.len());
                let arguments = application.arguments.slice(&rows.arguments)?;
                if method.declaration
                    != (s::DeclarationAddress {
                        artifact: s::ArtifactRef(0),
                        declaration: parent,
                    })
                    || arguments.get(regions.saturating_add(position as usize))
                        != Some(&s::Argument::Type(method.subject))
                {
                    return Err(
                        "source method request lost its exact declared Self argument mapping",
                    );
                }
                Ok(())
            }
            (None, None) => Ok(()),
            // Version thirteen: an inherent method is a direct target with no
            // trait goal; its consumer resolves the same impl member again.
            (Some(parent), None)
                if self.bodies
                    && matches!(
                        self.headers.header(parent, work)?,
                        Some(HeaderRef::Implementation(index))
                            if rows.implementations[index as usize].trait_application.is_none()
                    ) =>
            {
                Ok(())
            }
            _ => Err("source Call omitted or fabricated its actual associated method request"),
        }
    }
}

#[cfg(test)]
#[path = "../../../../../../../tests/invariants/guarded_member_rows.rs"]
mod tests;
