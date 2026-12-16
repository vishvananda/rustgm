use crate::syntax::BlockFlavor;

use super::{
    CONST_CAPTURE, Checker, ConstArgument, DefId, HashMap, IntType, Kind, List, Literal, Missing,
    Namespace, Primitive, Result, Shape, Site, Syntax, Terms, TypeId, UnaryOp, regions,
    split_arguments,
};

impl Checker<'_> {
    pub(in crate::names::types) fn repeat_length(
        &mut self,
        site: Site,
        reject_capture: bool,
    ) -> Result<super::super::ArrayCount> {
        use super::super::ArrayCount;
        if !self.flow.regions {
            return self.array_length(site).map(ArrayCount::Known);
        }
        let ty = Primitive::Integer(IntType::Usize).ty();
        Ok(
            match self.scalar_const_argument(
                site,
                ty,
                (
                    Some((site, "array length must be usize")),
                    reject_capture,
                    false,
                ),
            )? {
                ConstArgument::Parameter(def) => ArrayCount::Parameter(def),
                value @ ConstArgument::Scalar { .. } => {
                    ArrayCount::Known(u64::try_from(value.bits())?)
                }
                ConstArgument::Infer(_)
                | ConstArgument::Aggregate { .. }
                | ConstArgument::Variant { .. } => unreachable!(),
            },
        )
    }

    pub(in crate::names::types) fn const_parameter_type(&mut self, def: DefId) -> Result<TypeId> {
        if let Some(ty) = self.generics.const_parameter(def) {
            return Ok(ty);
        }
        let site = self.graph.def(def).source_site()?;
        if self.generics.active_const_types.contains(&def) {
            return Err(self.error(site, "invalid const parameter type"));
        }
        if self.generics.active_const_types.len() >= 128 {
            return Err(self.error(site, "const parameter type work budget exhausted"));
        }
        self.generics.active_const_types.push(def);
        let Syntax::Generic(index) = self.syntax(site) else {
            unreachable!()
        };
        let parameter = &self.graph.modules.file(site.file).arena.items.generics[index as usize];
        let annotation = site.child(parameter.ty.ok_or(Missing("type of a constant place"))?);
        let ty = self.item_annotation(&mut Terms::default(), &mut Vec::new(), annotation)?;
        match self.typed.types.get(ty) {
            Shape::Primitive(Primitive::Integer(_) | Primitive::Bool | Primitive::Char) => {}
            Shape::Aggregate(..) | Shape::Array(..) | Shape::Tuple(_) if self.for_lowir => {
                if !self.features.aggregate_const {
                    return Err(self.error(site, "aggregate const parameter types require min_adt_const_params or adt_const_params"));
                }
            }
            _ => return Err(self.error(site, "invalid const parameter type")),
        }
        self.generics.active_const_types.pop();
        self.generics.const_types.insert(def, ty);
        self.typed.definitions[def.index()] = Some(ty);
        Ok(ty)
    }

    pub(in crate::names::types) fn validate_const_parameter_markers(&mut self) -> Result<()> {
        use super::super::traits::{Application, Assumptions, TraitProof};

        let Some(marker) = self
            .constant_language
            .as_ref()
            .and_then(|language| language.parameter)
        else {
            if self.features.aggregate_const
                && let Some((site, _)) = self.generics.parameters.iter().find_map(|parameter| {
                    let ty = self.generics.const_parameter(parameter.def)?;
                    matches!(
                        self.typed.types.get(ty),
                        Shape::Aggregate(..) | Shape::Tuple(_) | Shape::Array(..)
                    )
                    .then_some((parameter.site, ty))
                })
            {
                return Err(self.error(
                    site,
                    "const parameter type must implement actual ConstParamTy",
                ));
            }
            return Ok(());
        };

        let mut completed = HashMap::default();
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let mut regions = regions::Proof::default();
        let unconditional = Assumptions::default();
        let mut assumptions = Assumptions::default();
        let mut implements =
            |checker: &mut Self, site, ty, scope: Option<(&Assumptions, u32)>| -> Result<bool> {
                if scope.is_none()
                    && let Some(&result) = completed.get(&ty)
                {
                    return Ok(result);
                }
                terms.reset();
                let (premises, binders) = scope.unwrap_or((&unconditional, 0));
                regions.start(binders, 0, &[]);
                for &(source, premise) in &premises.implied {
                    regions.predicate(&checker.typed, premise, true, source);
                }
                let result = proof
                    .check_application(
                        checker,
                        site,
                        &mut terms,
                        premises,
                        Application {
                            definition: marker,
                            subject: ty,
                            lifetimes: List::EMPTY,
                            arguments: List::EMPTY,
                        },
                        &mut regions,
                    )?
                    .is_some();
                if result {
                    regions.prove_capabilities(&checker.typed, checker.graph, site, [])?;
                    regions.check(checker.graph, site)?;
                }
                if scope.is_none() {
                    completed.insert(ty, result);
                }
                Ok(result)
            };

        let headers: Vec<_> = self
            .typed
            .traits
            .implementations
            .iter()
            .filter(|implementation| implementation.application.definition == marker)
            .copied()
            .collect();
        let mut children = Vec::new();
        for implementation in headers {
            let owner = implementation.owner;
            let Some(site) = self.graph.def(owner).site else {
                continue;
            };
            let subject = implementation.application.subject;
            let mut index = 0;
            while let Some(child) = super::super::super::layout::dependency(
                &self.typed.types,
                &self.typed.aggregates,
                subject,
                index,
            ) {
                children.push(child);
                index += 1;
            }
            if let Shape::Reference(false, _, child) = self.typed.types.get(subject) {
                children.push(child);
            }
            let scope = if !children.is_empty() && !self.owner_predicates(owner).is_empty() {
                assumptions.clear();
                assumptions.extend_impl_header(self, owner, site)?;
                Some((&assumptions, implementation.universals))
            } else {
                None
            };
            for child in children.drain(..) {
                if !implements(self, site, child, scope)? {
                    return Err(self.error(site, "ConstParamTy implementation requires every real child to implement actual ConstParamTy"));
                }
            }
        }
        for index in 0..self.generics.parameters.len() {
            let parameter = self.generics.parameters[index];
            let Some(ty) = self.generics.const_parameter(parameter.def) else {
                continue;
            };
            let scope = if self.typed.types.has_parameters(ty)
                && !self.owner_predicates(parameter.owner).is_empty()
            {
                assumptions.clear();
                assumptions.extend(self, parameter.owner, parameter.site)?;
                let binders = self
                    .typed
                    .contracts
                    .arities
                    .get(&parameter.owner)
                    .copied()
                    .unwrap_or(0);
                Some((&assumptions, binders))
            } else {
                None
            };
            if !implements(self, parameter.site, ty, scope)? {
                return Err(self.error(
                    parameter.site,
                    "const parameter type must implement actual ConstParamTy",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn const_argument_for_length(
        &mut self,
        site: Site,
        source: Site,
        ty: TypeId,
        reject_capture: bool,
    ) -> Result<ConstArgument> {
        self.scalar_const_argument(
            site,
            ty,
            (
                Some((source, "array length term must have type usize")),
                reject_capture,
                false,
            ),
        )
    }

    pub(in crate::names::types) fn const_argument(
        &mut self,
        site: Site,
        ty: TypeId,
        reject_capture: bool,
    ) -> Result<ConstArgument> {
        self.scalar_const_argument(site, ty, (None, reject_capture, false))
    }

    pub(in crate::names::types) fn legacy_const_argument(
        &mut self,
        site: Site,
        ty: TypeId,
        reject_capture: bool,
    ) -> Result<ConstArgument> {
        self.scalar_const_argument(site, ty, (None, reject_capture, true))
    }

    fn scalar_const_argument(
        &mut self,
        site: Site,
        ty: TypeId,
        (length, reject_capture, legacy): (Option<(Site, &str)>, bool, bool),
    ) -> Result<ConstArgument> {
        let standalone = match self.syntax(site) {
            Syntax::Block(BlockFlavor::Plain, statements, Some(tail))
                if self.children(site, statements).len() == 0 =>
            {
                site.child(tail)
            }
            _ => site,
        };
        let value = if let Some(&def) = self.references.get(&standalone)
            && self.graph.def(def).kind == Kind::Generic
            && self.graph.def(def).namespace == Namespace::Value
        {
            if reject_capture {
                return Err(self.error(standalone, CONST_CAPTURE));
            }
            let actual = self.const_parameter_type(def)?;
            if actual != ty {
                let (source, diagnostic) = length.unwrap_or((site, "incompatible types"));
                return Err(self.error(source, diagnostic));
            }
            ConstArgument::Parameter(def)
        } else {
            self.closed_const_scalar(site, ty, legacy)?
        };
        Ok(value)
    }

    fn closed_const_scalar(
        &mut self,
        source: Site,
        ty: TypeId,
        legacy: bool,
    ) -> Result<ConstArgument> {
        let mut site = source;
        for _ in 0..128 {
            match self.syntax(site) {
                Syntax::Group(child) | Syntax::Attributed(_, _, child) => site = site.child(child),
                Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, statements, Some(tail))
                | Syntax::Expansion(statements, Some(tail))
                    if self.children(site, statements).len() == 0 =>
                {
                    site = site.child(tail);
                }
                Syntax::Literal(id) => return self.const_scalar_literal(site, id, ty, false, site),
                Syntax::Unary(UnaryOp::Negate, operand) => {
                    let operand = site.child(operand);
                    if let Syntax::Literal(id) = self.syntax(operand) {
                        let argument = self.const_scalar_literal(operand, id, ty, true, site)?;
                        self.record_folded_source_argument_body(source);
                        return Ok(argument);
                    }
                    break;
                }
                Syntax::Binary(..) => {
                    let argument = self.type_level_argument(source, ty, legacy)?;
                    self.record_folded_source_argument_body(source);
                    return Ok(argument);
                }
                Syntax::Name | Syntax::Path(..) => {
                    let Some(&def) = self.references.get(&site) else {
                        if let Some((actual, bits)) = self.direct_primitive_constant(site)? {
                            if actual != ty {
                                return Err(self.error(site, "incompatible types"));
                            }
                            return Ok(ConstArgument::scalar(actual, bits));
                        }
                        if self.typed.traits.constants.is_some()
                            && self.associated_values.contains_key(&site)
                        {
                            break;
                        }
                        return Err(self.unresolved_value(site, "unsupported value declaration"));
                    };
                    let info = self.graph.def(def);
                    if info.namespace != Namespace::Value {
                        return Err(self.unresolved_value(site, "unsupported value declaration"));
                    }
                    if info.kind == Kind::Const {
                        if self.typed.traits.constant_owner(def).is_some() {
                            break;
                        }
                        return self.type_level_initializer(site, def, ty);
                    }
                    break;
                }
                _ => break,
            }
        }
        self.type_level_argument(source, ty, legacy)
    }

    pub(in crate::names::types) fn direct_primitive_constant(
        &self,
        site: Site,
    ) -> Result<Option<(TypeId, u128)>> {
        let Some(&owner) = self.associated_values.get(&site) else {
            return Ok(None);
        };
        if self.graph.def(owner).kind != Kind::Primitive {
            return Ok(None);
        }
        let Some(ty) = self.typed.definitions[owner.index()] else {
            return Ok(None);
        };
        let (Shape::Primitive(kind), Syntax::Path(_, segments)) =
            (self.typed.types.get(ty), self.syntax(site))
        else {
            return Ok(None);
        };
        let mut segments = self.children(site, segments).rev();
        let member = segments.next().ok_or(Missing("path segment"))?;
        let prefix = segments.next().ok_or(Missing("path segment"))?;
        let (regions, arguments) = split_arguments(self, prefix)?;
        if !regions.is_empty() || !arguments.is_empty() {
            return Err(self.error(site, "incorrect number of lifetime arguments"));
        }
        let name = match self.syntax(member) {
            Syntax::Name => member,
            Syntax::Applied(name, ..) => member.child(name),
            _ => return Ok(None),
        };
        let Some(bits) = super::super::super::patterns::ranks::scalar_limit(kind, self.name(name))
        else {
            return Ok(None);
        };
        self.check_primitive_constant_feature(site, kind)?;
        let (regions, arguments) = split_arguments(self, member)?;
        if !regions.is_empty() || !arguments.is_empty() {
            return Err(self.error(
                member,
                "primitive constants do not accept generic arguments",
            ));
        }
        Ok(Some((ty, bits)))
    }

    fn const_scalar_literal(
        &mut self,
        site: Site,
        id: u32,
        ty: TypeId,
        negative: bool,
        op: Site,
    ) -> Result<ConstArgument> {
        let mut overflow = false;
        let bits = self.literal(site, id, |literal| {
            match (literal, self.typed.types.get(ty)) {
                (Literal::Integer(value), Shape::Primitive(Primitive::Integer(kind)))
                    if value.suffix.is_none_or(|suffix| suffix == kind) =>
                {
                    let converted = value.convert(kind, negative).map_err(|_| {
                        self.error(op, "unary operator is not defined for this scalar type")
                    })?;
                    overflow = converted.overflow;
                    Ok(converted.bits)
                }
                (Literal::Boolean(value), Shape::Primitive(Primitive::Bool)) if !negative => {
                    Ok(u128::from(*value))
                }
                (Literal::Character(value), Shape::Primitive(Primitive::Char)) if !negative => {
                    Ok(u128::from(u32::from(*value)))
                }
                (Literal::Byte(value), Shape::Primitive(Primitive::Integer(IntType::U8)))
                    if !negative =>
                {
                    Ok(u128::from(*value))
                }
                _ => Err(self.error(site, "incompatible types")),
            }
        })?;
        if overflow {
            self.overflowing_literal(site, "integer literal is out of range for its type")?;
        }
        Ok(ConstArgument::scalar(ty, bits))
    }
}

impl ConstArgument {
    fn bits(self) -> u128 {
        let Self::Scalar { bits, .. } = self else {
            unreachable!()
        };
        u128::from_ne_bytes(bits)
    }
}
