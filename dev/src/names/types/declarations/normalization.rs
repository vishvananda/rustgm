use super::generics::Argument;
use super::{
    Annotation, Checker, DefId, InputType, List, Result, Shape, Site, Term, Terms, TypeId,
    TypedCrate,
};

impl Checker<'_> {
    pub(super) fn complete_selected_type(&mut self, site: Site, def: DefId) -> Result<TypeId> {
        if let Some(ty) = self.typed.definitions[def.index()] {
            return Ok(ty);
        }
        if self.generics.alias_is_active(def) {
            let definition = self.graph.def(def).site.unwrap_or(site);
            return Err(self.error(definition, "recursive type alias"));
        }
        if self.associated_type_depth == 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
        self.associated_type_depth += 1;
        self.note_header_type_publication();
        let result = self.complete_alias(def, &mut Terms::default(), &mut Vec::new());
        self.associated_type_depth -= 1;
        result?;
        Ok(self.typed.definition_type(def)?)
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn normalized_node(&self, site: Site) -> Option<(TypeId, TypeId)> {
        self.normalized_nodes.as_ref()?.get(&site).copied()
    }

    pub(super) fn source_type(&self, site: Site, current: Term) -> Option<TypeId> {
        let (original, normalized) = self.normalized_node(site)?;
        (original != normalized && current.concrete() == Some(normalized)).then_some(original)
    }

    pub(in crate::names::types) fn retain_normalized_node(
        &mut self,
        site: Site,
        original: TypeId,
        result: TypeId,
    ) {
        self.normalized_nodes
            .get_or_insert_with(Box::default)
            .insert(site, (original, result));
    }

    fn original_children(
        &mut self,
        list: List,
        sources: impl Iterator<Item = Option<Site>>,
    ) -> Option<List> {
        let normalized = self.normalized_nodes.as_ref()?;
        let children = self.types.lists.get(list);
        let mut retained = false;
        let mut original = None;
        for (index, (source, &child)) in sources.zip(children).enumerate() {
            if let Some(&(ty, _)) = source.and_then(|site| normalized.get(&site)) {
                retained = true;
                if ty != child {
                    original.get_or_insert_with(|| children.to_vec())[index] = ty;
                }
            }
        }
        original.map_or_else(
            || retained.then_some(list),
            |list| Some(self.types.lists.intern(&list)),
        )
    }
}

impl Annotation<'_, '_> {
    pub(super) fn retains_written_projections(&self) -> bool {
        self.checker.inspect_traits
            || self.projection_parent.is_some() && self.signature_source.is_some()
    }

    pub(super) fn retain_original_nominal(&mut self, site: Site, result: Term, children: &[Site]) {
        let Some(result) = result.concrete() else {
            return;
        };
        let typed = &mut self.checker.typed;
        let Some(normalized) = &typed.normalized_nodes else {
            return;
        };
        let Shape::Aggregate(def, index, regions, arguments) = typed.types.get(result) else {
            unreachable!();
        };
        let applied = typed.types.arguments.get(arguments);
        let mut retained = false;
        let mut original = None;
        for (index, (&child, &argument)) in children.iter().zip(applied).enumerate() {
            if let Argument::Type(current) = argument
                && let Some(&(ty, _)) = normalized.get(&child)
            {
                retained = true;
                if current.concrete() != Some(ty) {
                    original.get_or_insert_with(|| applied.to_vec())[index] = ty.into();
                }
            }
        }
        if retained {
            let original = if let Some(arguments) = original {
                let arguments = typed.types.arguments.intern(&arguments);
                typed
                    .types
                    .intern(Shape::Aggregate(def, index, regions, arguments))
            } else {
                result
            };
            typed.retain_normalized_node(site, original, result);
        }
    }

    pub(super) fn retain_original_type(&mut self, site: Site, child: Site, result: Term) {
        let typed = &mut self.checker.typed;
        let (Some(result), Some((original, _))) = (result.concrete(), typed.normalized_node(child))
        else {
            return;
        };
        let shape = typed.types.get(result).map(|_| original, |list| list);
        let original = typed.types.intern(shape);
        typed.retain_normalized_node(site, original, result);
    }

    pub(super) fn retain_original_tuple(&mut self, site: Site, result: Term, children: &[Site]) {
        let Some(result) = result.concrete() else {
            return;
        };
        let typed = &mut self.checker.typed;
        let Shape::Tuple(list) = typed.types.get(result) else {
            unreachable!()
        };
        if let Some(original) = typed.original_children(list, children.iter().copied().map(Some)) {
            let original = if original == list {
                result
            } else {
                typed.types.intern(Shape::Tuple(original))
            };
            typed.retain_normalized_node(site, original, result);
        }
    }

    pub(super) fn original_signature(
        &mut self,
        shape: Shape<TypeId>,
        inputs: &[InputType],
        output: Option<Site>,
    ) -> Option<Shape<TypeId>> {
        let typed = &mut self.checker.typed;
        typed.normalized_nodes.as_ref()?;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = shape
        else {
            unreachable!()
        };
        let original_parameters = typed
            .original_children(
                parameters,
                inputs.iter().map(|input| match *input {
                    InputType::Annotation(site) | InputType::ExplicitReceiver(site, _) => {
                        Some(site)
                    }
                    _ => None,
                }),
            )
            .unwrap_or(parameters);
        let original_result = output
            .and_then(|site| typed.normalized_node(site))
            .map_or(result, |(original, _)| original);
        (original_parameters != parameters || original_result != result).then_some(
            Shape::Function {
                binders,
                parameters: original_parameters,
                result: original_result,
                unsafe_,
                abi,
                variadic,
            },
        )
    }
}
