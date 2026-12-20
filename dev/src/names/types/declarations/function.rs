use super::{
    Abi, Binder, Checker, DefId, Function, FunctionQualifiers, InputType, List, NodeId, Parameter,
    Result, Shape, Site, Syntax, Term, TypeId, store,
};

impl Checker<'_> {
    pub(super) fn async_declaration_form(
        &self,
        id: DefId,
        source: Site,
        qualifiers: &FunctionQualifiers,
        abi: Abi,
        body: bool,
    ) -> Result<(bool, bool)> {
        let asynchronous = qualifiers.asynchronous
            && self.for_lowir
            && self.graph.has_source_sysroot()
            && abi == Abi::Rust
            && !qualifiers.external()
            && !qualifiers.constant;
        let async_drop = self
            .graph
            .role(crate::names::source_bindings::Role::AsyncDropInPlace)
            == Some(id);
        if qualifiers.asynchronous && !asynchronous
            || qualifiers.external() && abi == Abi::Rust && !self.rust_abi(source, qualifiers)
        {
            return Err(self.error(
                source,
                "foreign and async functions are outside the type inspection profile",
            ));
        }
        if async_drop && (!asynchronous || !body) {
            return Err(self.error(source, "incorrect async drop language item declaration"));
        }
        Ok((asynchronous, async_drop))
    }

    pub(super) fn publish_function_declaration(
        &mut self,
        (id, source, signature, original): (DefId, Site, TypeId, Option<TypeId>),
        (body, binder, async_drop): (Option<NodeId>, Binder, bool),
        (input, parameters, required_trait): (Vec<(Site, Site, InputType)>, List, bool),
        facts: &mut Vec<(Site, Term)>,
        is_destructor: bool,
    ) -> Result<()> {
        let first_parameter = u32::try_from(self.typed.parameters.len())?;
        let foreign_simd_types = self.listing.types
            && self.graph.requests_feature("repr_simd")
            && self
                .library
                .is_some_and(|library| library.imports.contains_key(&id));
        for (index, (param, pattern, input)) in input.into_iter().enumerate() {
            let ty = self.typed.types.lists.get(parameters)[index];
            if self.listing.types
                && !matches!(input, InputType::Annotation(_))
                && let Some(&def) = self.bindings.get(&pattern)
            {
                let mutable = matches!(self.syntax(pattern), Syntax::Binding { mutable: true, .. });
                self.typed
                    .inspected_receivers
                    .push((param, pattern, def, ty, mutable));
            }
            if required_trait {
                if !(self.is_anonymous_trait_parameter(pattern)
                    || self.inspect_source_types() && matches!(input, InputType::Annotation(_)))
                {
                    self.record(param, ty, None);
                }
                continue;
            }
            if foreign_simd_types {
                continue;
            }
            let (pattern, def) = self.declare_pattern(pattern, ty)?;
            if body.is_some() && (self.requests.bodies || !self.direct_pattern(pattern)) {
                self.typed.parameters.push(Parameter {
                    source: pattern.node,
                    def,
                    ty,
                    index: u32::try_from(index)?,
                });
            }
            self.record(param, ty, None);
        }
        self.publish_type_facts(facts)?;
        if self.listing.semantics && !is_destructor {
            self.retain_captured_signature(id, signature);
        }
        let ty = self.typed.types.intern(Shape::Item(
            id,
            signature,
            store::List::EMPTY,
            store::List::EMPTY,
        ));
        self.typed.definitions[id.index()] = Some(ty);
        self.record(source, ty, None);
        if let Some(original) = original {
            let original =
                self.typed
                    .types
                    .intern(Shape::Item(id, original, List::EMPTY, List::EMPTY));
            self.typed.retain_normalized_node(source, original, ty);
        }
        // The language item declares a compiler-generated future whose code
        // is selected at a concrete use. The written block is a placeholder.
        let Some(body) = body.filter(|_| !async_drop) else {
            return Ok(());
        };
        let body = source.child(body);
        if !binder.names.is_empty() {
            self.body_binders.insert(body, binder);
        }
        if self.constants.calls && self.typed.can_eval_function(self.graph, id, source) {
            self.const_facts
                .functions
                .insert(id, self.typed.functions.len());
        }
        self.typed.functions.push(Function {
            hints: self
                .attributes
                .as_ref()
                .map(|a| a.codegen_hints(source))
                .unwrap_or_default(),
            def: id,
            source,
            signature,
            body,
            parameters: (first_parameter, u32::try_from(self.typed.parameters.len())?),
            facts: u32::MAX,
        });
        Ok(())
    }
}
