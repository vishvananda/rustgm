//! Build authored generator control flow separately from its construction site.
use super::{
    Body, Builder, Declarations, Error, NodeId, NodeKey, Owner, Program, Report, Rvalue, Scratch,
    ValueId, scopes,
};
use crate::{
    sema::nested_outputs::GeneratorBlock,
    types::{GenericArgs, Kind},
};

pub(super) fn concrete(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    program: &mut Program,
    mut drops: Option<&mut crate::types::destruction::NeedsDrop>,
    retained: &impl Fn(crate::resolve::model::DefId) -> bool,
) -> Result<(), Error> {
    for (source, block) in ordered(facts) {
        if !retained(block.body.owner) {
            program.bodies.push(original(
                report,
                facts,
                scratch,
                source,
                block,
                drops.as_deref_mut(),
            )?);
        }
    }
    Ok(())
}

pub(super) fn ordered(facts: &Declarations) -> Vec<(NodeKey, &GeneratorBlock)> {
    let mut generators: Vec<_> = facts.generator_blocks().collect();
    generators.sort_unstable_by_key(|(_, block)| block.body.owner.0);
    generators
}

pub(super) fn original(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    source: NodeKey,
    block: &GeneratorBlock,
    drops: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<Body, Error> {
    require_current(facts, source, block).map_err(|e| report.body_error(source, e))?;
    let scope_plan = scopes::generator_with_scratch(
        report,
        facts,
        source,
        block,
        std::mem::take(&mut scratch.scopes),
    )?;
    let owner = Owner::GeneratorBody {
        definition: block.body.owner,
        generator: block.body.result,
        signature: block.body.signature,
    };
    let body = Body::original(owner, block.body.origin, block.body.returned());
    let parameters = block.coroutine.map(|coroutine| coroutine.parameters);
    let mut body = Builder::new(report, facts, scratch, body, scope_plan, drops)?
        .run_root(block.authored_body(source.node), parameters)
        .map_err(|e| report.diagnostic(e))?;
    crate::body::constants::eligibility(report, facts, &body)?;
    crate::body::instantiate::close_inline_operands(facts, &mut body)
        .map_err(|e| report.body_error(source, e))?;
    Ok(body)
}

fn require_current(
    facts: &Declarations,
    source: NodeKey,
    block: &GeneratorBlock,
) -> Result<(), &'static str> {
    let Some(Kind::Opaque(identity, GenericArgs::EMPTY)) = facts.types.kind(block.body.result)
    else {
        return Err("generator body lost its actual closed expression type");
    };
    let declaration = facts
        .opaques
        .declarations
        .get(&identity)
        .ok_or("generator body lost its actual opaque declaration")?;
    declaration.require_current(facts, identity)?;
    if declaration.owner != block.body.owner
        || declaration.application != block.body.result
        || declaration.source()? != source
        || block.body.origin != source.into()
        || block.root.node.ty != Some(block.body.returned())
    {
        return Err("generator body changed its authored expression or storage owner");
    }
    Ok(())
}

impl Builder<'_> {
    pub(super) fn construct_generator(&mut self, node: NodeId) -> Result<(), Error> {
        let source = NodeKey {
            node,
            ..self.source
        };
        let block = self
            .facts
            .generator_block(source)
            .ok_or_else(|| self.error(node, "generator construction has no checked body"))?;
        require_current(self.facts, source, block).map_err(|e| self.error(node, e))?;
        let ty = self.ty(node)?;
        if block.body.result != ty {
            return Err(self.error(node, "generator construction changed its checked result"));
        }
        let inputs = if let Some(environment) = block.environment.as_deref() {
            self.capture_arguments(node, &environment.field_types, Some(environment))?
        } else {
            self.block_capture_arguments(node, &block.inputs)?
        };
        let value = self.evaluate(
            node,
            ty,
            Rvalue::Generator {
                origin: source.into(),
                inputs,
            },
        )?;
        self.save(node, value)
    }

    pub(super) fn yield_item(
        &mut self,
        node: NodeId,
        written: Option<NodeId>,
    ) -> Result<ValueId, Error> {
        let Owner::GeneratorBody { definition, .. } = self.body.owner else {
            return Err(self.error(node, "yield needs an actual authored generator body"));
        };
        let block = self
            .facts
            .generator_block(self.source)
            .filter(|block| block.body.owner == definition)
            .ok_or_else(|| self.error(node, "yield lost its actual generator owner"))?;
        let value = if let Some(written) = written {
            self.value(written)?
        } else {
            self.unit(node)?
        };
        let resume = block.body.resumed();
        if self.body.values[value.0 as usize].ty != block.body.item || self.ty(node)? != resume {
            return Err(self.error(node, "yield changed its proved item or resume type"));
        }
        self.evaluate(node, resume, Rvalue::Yield { value })
    }
}
