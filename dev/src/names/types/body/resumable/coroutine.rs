use super::{
    Argument, Body, Checker, Children, Class, Operation, PendingOp, Region, Result, Role, Shape,
    Site, Suspension, Syntax, UNIT, Value, store,
};
use crate::syntax::items::Shape as Form;
use store::List;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn coroutine(
        &mut self,
        source: Site,
        parameters: Children,
        (result, body): (Option<Site>, Site),
        moving: bool,
    ) -> Result<Value> {
        let def = self.checker.bindings[&source];
        let graph = self.checker.graph;
        let arena = &graph.modules.file(source.file).arena;
        let mut parameters = arena
            .children(parameters)
            .filter_map(|node| graph.unwrapped(source.child(node)));
        let parameter = parameters.next();
        if parameters.next().is_some() {
            return Err(self
                .checker
                .error(source, "coroutine expects at most one resume parameter"));
        }
        let parameter = parameter.map(|site| {
            let Syntax::Parameter(pattern, annotation) = self.checker.syntax(site) else {
                unreachable!()
            };
            (
                site,
                source.child(pattern),
                annotation.map(|id| source.child(id)),
            )
        });
        let input = match parameter {
            Some((_, _, Some(annotation))) => self.annotation(annotation)?,
            Some(_) => self.scratch.terms.variable(Class::Any),
            None => UNIT.into(),
        };
        let item = self.scratch.terms.variable(Class::Any);
        let output = if let Some(site) = result {
            self.annotation(site)?
        } else {
            self.scratch.terms.variable(Class::Any)
        };
        let suspension = Suspension::Coroutine {
            def,
            input,
            item,
            moving,
        };
        self.check_resumable_body(source, suspension, output, |check| {
            if let Some((parameter, pattern, _)) = parameter {
                check.select_binding(pattern, input, false, None)?;
                check.record(parameter, input, None, None);
            }
            check.expect(body, output, body, true)?;
            Ok(())
        })?;
        self.checker.require_coroutine_contract(source)?;
        let mut arguments = vec![
            Argument::Type(input),
            Argument::Type(item),
            Argument::Type(output),
        ];
        arguments.extend(self.frame_arguments()?);
        let ty = self
            .scratch
            .terms
            .coroutine(&mut self.checker.typed.types, def, &arguments);
        if self.checker.requests.bodies && !self.checker.listing.types {
            self.scratch
                .operations
                .push((source, PendingOp::Known(Operation::Coroutine)));
        }
        Ok(self.simple(source, Value::new(ty)))
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn require_coroutine_contract(&mut self, site: Site) -> Result<()> {
        if self.typed.coroutine_variants.is_none() {
            self.typed.coroutine_variants = Some(self.check_coroutine_contract(site)?);
        }
        Ok(())
    }

    fn check_coroutine_contract(&mut self, source: Site) -> Result<[u32; 2]> {
        let message = "coroutine requires its actual resume, Yield and Return declarations";
        let (owner, method) =
            self.source_trait_method(source, Role::CoroutineResume, (message, message))?;
        let graph = self.graph;
        let (Some(pin), Some(state), Some(item), Some(output)) = (
            graph.role(Role::Pin),
            graph.role(Role::CoroutineState),
            graph.role(Role::CoroutineYield),
            graph.role(Role::CoroutineReturn),
        ) else {
            return Err(self.error(source, message));
        };
        let Some((1, &[receiver, input], result)) = self.source_method_signature(method) else {
            return Err(self.error(source, message));
        };
        let typed = &self.typed;
        let identity = typed.traits.identities[&owner];
        if graph.role(Role::Coroutine) != Some(owner)
            || !self.source_required_method(method)
            || identity.lifetimes != List::EMPTY
            || typed.types.arguments.get(identity.arguments) != [input.into()]
            || self.pinned_self_region(receiver, pin, identity.subject)
                != Some(Region::Bound { depth: 0, index: 0 })
        {
            return Err(self.error(source, message));
        }
        let Shape::Aggregate(result_def, nominal, List::EMPTY, args) = typed.types.get(result)
        else {
            return Err(self.error(source, message));
        };
        let [Argument::Type(yielded), Argument::Type(returned)] = typed.types.arguments.get(args)
        else {
            return Err(self.error(source, message));
        };
        let projects = |member, ty| {
            matches!(
                typed.types.get(ty),
                Shape::Projection(actual, subject, List::EMPTY, arguments)
                    if actual == member && subject == identity.subject && arguments == identity.arguments
            )
        };
        if result_def != state
            || !projects(item, yielded.resolved_type()?)
            || !projects(output, returned.resolved_type()?)
        {
            return Err(self.error(source, message));
        }
        self.coroutine_state_variants(source, nominal)
    }

    fn coroutine_state_variants(&self, source: Site, nominal: u32) -> Result<[u32; 2]> {
        let invalid = || {
            self.error(
                source,
                "CoroutineState requires two variants with the actual payloads",
            )
        };
        let typed = &self.typed;
        let declaration = &typed.aggregates.nominals[nominal as usize];
        let Shape::Aggregate(_, _, List::EMPTY, arguments) = typed.types.get(declaration.ty) else {
            return Err(invalid());
        };
        let [Argument::Type(item), Argument::Type(output)] = typed.types.arguments.get(arguments)
        else {
            return Err(invalid());
        };
        if !declaration.is_enum || declaration.variants.len() != 2 || item == output {
            return Err(invalid());
        }
        let mut variants = [None; 2];
        for index in declaration.variants.clone() {
            let variant = &typed.aggregates.variants[index as usize];
            let fields = &typed.aggregates.fields
                [variant.fields.start as usize..variant.fields.end as usize];
            let (Form::Tuple, [field]) = (variant.form, fields) else {
                return Err(invalid());
            };
            let payload = field.ty.into();
            let position = [*item, *output]
                .into_iter()
                .position(|formal| formal == payload)
                .ok_or_else(invalid)?;
            if variants[position].replace(index).is_some() || variant.expression.is_some() {
                return Err(invalid());
            }
        }
        Ok(variants.map(Option::unwrap))
    }
}
