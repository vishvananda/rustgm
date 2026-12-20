use super::{
    Body, FramePlanner, Graph, HashMap, Instance, List, Model, Result, Shape, Site, TypeId,
    TypedCrate,
};

pub(super) fn capture_projection_count(
    typed: &TypedCrate,
    model: &Model,
    body: &Body,
    frame: TypeId,
) -> Result<u32> {
    if let Some((_, projections)) = typed.imported_async_closure_frame(frame) {
        return Ok(projections);
    }
    if let Some(def) = typed.frame_owner(frame)
        && let Some(env) = typed.resumable_environment(def)
    {
        return Ok(u32::try_from(
            env.fields.iter().filter(|field| !field.owned).count(),
        )?);
    }
    typed
        .async_closure_owner(frame)
        .and_then(|closure| typed.environment(closure))
        .map_or(Ok(0), |environment| {
            let reference = matches!(
                typed.types.get(model.locals(body)[0].ty),
                Shape::Reference(..)
            );
            let borrowed = environment
                .fields
                .iter()
                .filter(|field| !field.owned)
                .count();
            Ok(u32::try_from(
                usize::from(reference) + environment.fields.len() + borrowed,
            )?)
        })
}

impl FramePlanner {
    pub(super) fn prepare_async_closures(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        unit_signature: TypeId,
        blocks: &mut HashMap<u32, Vec<(Site, TypeId)>>,
    ) -> Result<()> {
        if typed.async_closures.is_none() {
            return Ok(());
        }
        let mut concrete = Vec::new();
        for index in 0..typed.types.shapes.len() {
            let call = TypeId::new(index);
            let Some(closure) = typed.async_closure_owner(call) else {
                continue;
            };
            if typed.types.has_parameters(call)
                || typed.imported_async_closure_frame(call).is_some()
            {
                continue;
            }
            let Shape::Future(owner, regions, arguments) = typed.types.get(call) else {
                unreachable!()
            };
            let frame = typed
                .types
                .intern(Shape::Future(owner, List::EMPTY, arguments));
            if regions != List::EMPTY {
                typed
                    .types
                    .opaque_storage
                    .get_or_insert_with(Box::default)
                    .insert(call, frame);
            }
            concrete.push((frame, closure));
        }
        for (frame, closure) in concrete {
            let facts = typed
                .closure_body(closure.symbol())
                .ok_or(crate::names::Missing("checked closure body"))?
                .facts;
            // Authored children can be stored by value in either call mode.
            for (site, ty) in blocks.remove(&facts).into_iter().flatten() {
                self.prepare_authored_block(graph, typed, (site, facts, ty), unit_signature)?;
            }
            self.prepare_async_closure(graph, typed, frame, closure)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_async_closure(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        frame: TypeId,
        closure: crate::names::types::ClosureId,
    ) -> Result<()> {
        if typed.generator_body(frame).is_some() {
            return Ok(());
        }
        let function = *typed
            .closure_body(closure.symbol())
            .ok_or(crate::names::Missing("checked closure body"))?;
        self.scratch.facts.load_reused(typed, function.facts);
        typed.build_future_cfg(
            graph,
            (&mut self.model, &mut self.scratch),
            &function,
            (function.signature, None),
            frame,
        )?;
        let captures = (function.parameters.1 - function.parameters.0) as usize
            + usize::from(typed.environment(closure).is_some());
        self.seal(
            graph,
            typed,
            (function.body, Some(function.facts)),
            frame,
            captures,
        )
    }

    pub(in crate::names::types) fn prepare_imported_async_closure(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        frame: TypeId,
        instance: &Instance,
    ) -> Result<()> {
        let imported = &typed.imported_bodies[&instance.def];
        imported.frame_control(
            &mut self.scratch.generator_loop_exits,
            &mut self.scratch.await_children,
        )?;
        imported.append_resume(typed, &mut self.model, instance)?;
        let source = imported.source();
        let Shape::Function { parameters, .. } = typed.types.get(instance.signature) else {
            unreachable!()
        };
        let captures = typed.types.lists.get(parameters).len();
        self.seal(graph, typed, (source, None), frame, captures)
    }
}
