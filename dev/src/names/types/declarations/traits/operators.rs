use super::{
    Abi, Application, Argument, BinaryOp, Checker, DefId, List, Primitive, Region, Result, Schema,
    Shape, Site, TypeId, UNIT, UnaryOp, instances, store,
};
use crate::names::external::{Operator, OperatorHeader};
use crate::source::Missing;

impl Checker<'_> {
    pub(in crate::names::types) fn source_operator_method(
        &mut self,
        site: Site,
        operator: Operator,
        def: DefId,
    ) -> Result<DefId> {
        if let Some(&method) = self
            .source_operator_methods
            .as_deref()
            .and_then(|methods| methods.get(&def))
        {
            return Ok(method);
        }
        if !self.typed.traits.schemas.contains_key(&def) && self.graph.def(def).site.is_none() {
            self.demand_imported_declaration(def, site)?;
        }
        let source = self.graph.def(def).site.unwrap_or(site);
        let method = self
            .checked_source_operator_method(def, operator)
            .ok_or_else(|| self.error(source, "incorrect source operator declaration"))?;
        self.source_operator_methods
            .get_or_insert_with(Box::default)
            .insert(def, method);
        Ok(method)
    }

    pub(in crate::names::types) fn validate_source_value_operators(&mut self) -> Result<()> {
        if !self.for_lowir || !self.graph.source_provider() {
            return Ok(());
        }
        for &operator in Operator::ALL {
            if let Some(def) = operator
                .source_value_role()
                .and_then(|role| self.graph.role(role))
            {
                self.source_operator_method(self.graph.def(def).source_site()?, operator, def)?;
            }
        }
        Ok(())
    }

    fn checked_source_operator_method(&self, def: DefId, operator: Operator) -> Option<DefId> {
        let types = &self.typed.types;
        let identity = self.typed.traits.identities.get(&def)?;
        let input = |argument| match argument {
            Argument::Type(ty) => ty.concrete(),
            Argument::Const(_) => None,
        };
        let rhs = match (operator, types.arguments.get(identity.arguments)) {
            (Operator::Binary(_), &[argument]) => Some(input(argument)?),
            (Operator::Unary(_), []) => None,
            _ => return None,
        };
        let name = self.graph.names.find(operator.names().1)?;
        let method = *self.typed.traits.method_names.get(&(def, name))?;
        let Shape::Item(_, signature, ..) = types.get(self.typed.definitions[method.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        } = types.get(signature)
        else {
            return None;
        };
        let inputs = types.lists.get(parameters);
        if operator.assignment() {
            let [receiver, operand] = *inputs else {
                return None;
            };
            return (identity.lifetimes == List::EMPTY
                && binders == 1 && result == store::UNIT && Some(operand) == rhs
                && matches!(types.get(receiver), Shape::Reference(true, Region::Bound { depth: 0, index: 0 }, subject)
                    if subject == identity.subject))
                .then_some(method);
        }
        let Shape::Projection(output, subject, lifetimes, arguments) = types.get(result) else {
            return None;
        };
        let output_name = self.graph.names.find("Output")?;
        (identity.lifetimes == List::EMPTY
            && binders == 0
            && inputs
                .iter()
                .copied()
                .eq(std::iter::once(identity.subject).chain(rhs))
            && subject == identity.subject
            && arguments == identity.arguments
            && lifetimes == List::EMPTY
            && self.graph.def(output).name == output_name
            && types
                .projection_header(output)
                .is_some_and(|(owner, _)| owner == def))
        .then_some(method)
    }

    pub(in crate::names::types::declarations) fn reserve_operators(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        let index = self.graph.index_operator(false).copied();
        for &header in &self.graph.operators {
            self.reserve_operator(header, index)?;
        }
        Ok(())
    }

    fn reserve_operator(
        &mut self,
        header: OperatorHeader,
        index: Option<OperatorHeader>,
    ) -> std::result::Result<(), Missing> {
        let OperatorHeader {
            definition,
            subject,
            rhs,
            output,
            method,
            source,
            ..
        } = header;
        let self_def = subject;
        let indexing = matches!(header.operator, Operator::Index(_));
        let subject = self
            .typed
            .types
            .parameter(self_def, !indexing, false, false);
        self.typed.definitions[self_def.index()] = Some(subject);
        self.typed
            .types
            .parameter_origins
            .insert(self_def, (self_def, 0));
        let operand = if let Some(rhs) = rhs {
            self.reserve_library_parameters(definition, &[rhs], source)?;
            if !indexing {
                let slot = self.generics.range(definition).start;
                self.generics.parameters[slot].default = Some(source);
                self.generics.defaults.insert(rhs, subject.into());
            }
            Some(self.typed.definition_type(rhs)?)
        } else {
            None
        };
        let types = &mut self.typed.types;
        let mut arguments = List::EMPTY;
        if let Some(operand) = operand {
            arguments = types.arguments.intern(&[operand.into()]);
        }
        let application = Application {
            definition,
            subject,
            arguments,
            lifetimes: List::EMPTY,
        };
        let traits = &mut self.typed.traits;
        traits.schemas.insert(
            definition,
            Schema {
                self_def,
                lifetimes: 0,
                unsafe_: false,
                auto: false,
                sized_self: types.sized(subject),
            },
        );
        traits.identities.insert(definition, application);

        let borrow = header.operator.receiver_borrow();
        let binder = Region::Bound { depth: 0, index: 0 };
        let receiver = if let Some(mutable) = borrow {
            types.intern(Shape::Reference(mutable, binder, subject))
        } else {
            subject
        };
        let mut inputs = [receiver, receiver];
        if let Some(operand) = operand {
            inputs[1] = operand;
        }
        let result = if let Some(output) = output {
            let results = traits.results.get_or_insert_with(Box::default);
            results.reserve_library_member(self.graph, types, definition, output, !indexing);
            if !indexing {
                results.record_library_method(method, output);
            }
            let projection =
                types.formal_projection(output, application, (List::EMPTY, List::EMPTY))?;
            self.typed.definitions[output.index()] = Some(projection);
            projection
        } else if header.operator == Operator::Index(true) {
            let index = index.ok_or(Missing("Index supertrait"))?;
            let parent = Application {
                definition: index.definition,
                ..application
            };
            traits
                .supertraits
                .insert(definition, vec![(source, parent)]);
            types.formal_projection(
                index.output.ok_or(Missing("Index output"))?,
                parent,
                (List::EMPTY, List::EMPTY),
            )?
        } else {
            UNIT
        };
        let result = if indexing {
            types.intern(Shape::Reference(
                borrow.ok_or(Missing("receiver borrow for indexing"))?,
                binder,
                result,
            ))
        } else {
            result
        };
        let parameters = types
            .lists
            .intern(&inputs[..=usize::from(operand.is_some())]);
        let signature = types.intern(Shape::Function {
            binders: u32::from(borrow.is_some()),
            parameters,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        let item = types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY));
        self.typed.definitions[method.index()] = Some(item);
        self.typed.templates.insert(
            method,
            instances::Template::new(std::iter::once(self_def).chain(rhs)),
        );
        traits
            .method_names
            .insert((definition, self.graph.def(method).name), method);
        traits.method_traits.insert(method, (definition, self_def));
        traits
            .library_methods
            .entry(definition)
            .or_default()
            .push((method, u32::from(borrow.is_some())));
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn builtin_operator_projection(
        &self,
        member: DefId,
        goal: Application,
    ) -> Option<TypeId> {
        let header = self.graph.operator_trait(goal.definition)?;
        (header.output == Some(member))
            .then(|| self.builtin_operator_result(goal))
            .flatten()
    }

    pub(in crate::names::types) fn builtin_operator_receiver(
        &mut self,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        let Some(header) = self.graph.operator_trait(definition) else {
            return false;
        };
        let scalar = match self.typed.types.get(subject) {
            Shape::Reference(false, _, referent) if !header.operator.assignment() => referent,
            _ => subject,
        };
        if !matches!(self.typed.types.get(scalar), Shape::Primitive(_)) {
            return false;
        }
        let arguments = if header.rhs.is_some() {
            self.typed.types.arguments.intern(&[scalar.into()])
        } else {
            List::EMPTY
        };
        self.builtin_operator_result(Application {
            definition,
            subject,
            arguments,
            lifetimes: List::EMPTY,
        })
        .is_some()
    }

    pub(in crate::names::types) fn builtin_operator_result(
        &self,
        goal: Application,
    ) -> Option<TypeId> {
        let header = self.graph.operator_trait(goal.definition)?;
        let types = &self.typed.types;
        let scalar = |ty, forward| match types.get(ty) {
            Shape::Primitive(primitive) => Some((primitive, ty)),
            Shape::Reference(false, _, referent) if forward => match types.get(referent) {
                Shape::Primitive(primitive) => Some((primitive, referent)),
                _ => None,
            },
            _ => None,
        };
        let assignment = header.operator.assignment();
        let (left, result) = scalar(goal.subject, !assignment)?;
        match (header.operator, types.arguments.get(goal.arguments)) {
            (Operator::Unary(UnaryOp::Negate), []) => match left {
                Primitive::Float(_) => Some(result),
                Primitive::Integer(width) if width.is_signed() => Some(result),
                _ => None,
            },
            (Operator::Unary(UnaryOp::Not), []) => {
                matches!(left, Primitive::Integer(_) | Primitive::Bool).then_some(result)
            }
            (Operator::Binary(op), [Argument::Type(right)]) => {
                let (right, _) = scalar(right.concrete()?, true)?;
                let op = if assignment {
                    op.compound_operator()
                } else {
                    op
                };
                primitive_binary_operator(op, left, right).then_some(if assignment {
                    UNIT
                } else {
                    result
                })
            }
            _ => None,
        }
    }
}

pub(in crate::names::types) fn primitive_binary_operator(
    op: BinaryOp,
    left: Primitive,
    right: Primitive,
) -> bool {
    use BinaryOp::{Add, BitAnd, BitOr, BitXor, Div, Mul, Rem, Shl, Shr, Sub};
    match op {
        Shl | Shr => matches!(
            (left, right),
            (Primitive::Integer(_), Primitive::Integer(_))
        ),
        BitAnd | BitOr | BitXor => {
            left == right && matches!(left, Primitive::Integer(_) | Primitive::Bool)
        }
        Add | Sub | Mul | Div | Rem => {
            left == right && matches!(left, Primitive::Integer(_) | Primitive::Float(_))
        }
        _ => false,
    }
}
