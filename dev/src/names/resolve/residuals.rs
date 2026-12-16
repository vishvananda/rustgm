use super::{
    Children, Error, NodeId, Resolver, Result, Role, ScopeFlags, ScopeId, Site, Syntax, UnaryOp,
};
use crate::names::source_bindings::Role as Language;
use crate::source::Span;
use crate::syntax::{Arena, BlockFlavor, PatternFlavor};

impl Resolver {
    pub(super) fn lower_residual_syntax(&mut self, site: Site, scope: ScopeId) -> Result<bool> {
        match self.graph.syntax(site) {
            Syntax::TryBlock(block) => {
                self.lower_try_block(site, scope, block)?;
                Ok(true)
            }
            Syntax::Unary(UnaryOp::Try, operand) => {
                self.lower_question_mark(site, scope, operand)?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn residual_target(&self, mut scope: ScopeId) -> Option<Span> {
        if self.residual_targets.is_empty() {
            return None;
        }
        loop {
            if let Some(&label) = self.residual_targets.get(&scope) {
                return Some(label);
            }
            let region = self.graph.scope(scope);
            if region.flags.has(ScopeFlags::BARRIER) || region.flags.has(ScopeFlags::CLOSURE) {
                return None;
            }
            scope = region.parent?;
        }
    }

    fn lower_try_block(&mut self, site: Site, outer: ScopeId, body: NodeId) -> Result {
        let original = self.graph.modules.file(site.file).span(site.node);
        let expansion = self
            .graph
            .expansion
            .as_ref()
            .ok_or(crate::source::Missing("residual expansion state"))?;
        if !self.graph.requests_feature("try_blocks")
            && !expansion.permits_feature(site.file, original.start, "try_blocks")
        {
            return Err(self
                .graph
                .error(site, "try blocks require feature `try_blocks`"));
        }
        // The dollar sign keeps compiler bindings outside Rust's lexical names.
        let label_name = format!("'$try{}", site.node.index());
        let file = &mut self.graph.modules.files[site.file.index()];
        let start = file.source.len();
        let failure =
            |error: crate::source::Diagnostic| Error::new(site.file, original.start, error.message);
        let label = file.source.append(&label_name).map_err(failure)?;
        let output = file.source.append("from_output").map_err(failure)?;
        let expansion = self
            .graph
            .expansion
            .as_mut()
            .ok_or(crate::source::Missing("residual expansion state"))?;
        expansion.record_desugared_source(
            site.file,
            Span {
                start,
                end: file.source.len(),
            },
            original,
        );
        expansion
            .language_names
            .insert((site.file, output.start), Language::TryTraitFromOutput);
        let arena = &mut file.arena;
        let tail = language_call(arena, output, body);
        let block = arena.push(
            original,
            Syntax::Block(BlockFlavor::Plain, Children::default(), Some(tail)),
        );
        let replacement = arena.push(original, Syntax::Label(label, block));
        arena.replace(site.node, replacement);
        file.intern_generated(&mut self.graph.names);
        let inner = self.region(site, outer, ScopeFlags::default());
        self.residual_targets.insert(inner, label);
        self.push(site.file, block, inner, Role::Value);
        Ok(())
    }

    fn lower_question_mark(&mut self, site: Site, scope: ScopeId, operand: NodeId) -> Result {
        let label = self.residual_target(scope);
        let (residual_name, residual_role) = if label.is_some() {
            ("into_try_type", Language::ResidualIntoTryType)
        } else {
            ("from_residual", Language::TryTraitFromResidual)
        };
        let file = &mut self.graph.modules.files[site.file.index()];
        let original = file.span(site.node);
        let start = file.source.len();
        let failure =
            |error: crate::source::Diagnostic| Error::new(site.file, original.start, error.message);
        let branch = file.source.append("branch").map_err(failure)?;
        let residual = file.source.append(residual_name).map_err(failure)?;
        let success = file.source.append("Continue").map_err(failure)?;
        let failure_variant = file.source.append("Break").map_err(failure)?;
        let value = file.source.append("$try_value").map_err(failure)?;
        let expansion = self
            .graph
            .expansion
            .as_mut()
            .ok_or(crate::source::Missing("residual expansion state"))?;
        expansion.record_desugared_source(
            site.file,
            Span {
                start,
                end: file.source.len(),
            },
            original,
        );
        for (span, role) in [
            (branch, Language::TryTraitBranch),
            (residual, residual_role),
            (success, Language::ControlFlowContinue),
            (failure_variant, Language::ControlFlowBreak),
        ] {
            expansion
                .language_names
                .insert((site.file, span.start), role);
        }
        let arena = &mut file.arena;
        let branch = language_call(arena, branch, operand);
        let next = arena.push(value, Syntax::Name);
        let ok = variant_arm(arena, success, value, next);
        let failure_value = arena.push(value, Syntax::Name);
        let converted = language_call(arena, residual, failure_value);
        let transfer = if label.is_some() {
            Syntax::Break(label, Some(converted))
        } else {
            Syntax::Return(Some(converted))
        };
        let returned = arena.push(residual, transfer);
        let err = variant_arm(arena, failure_variant, value, returned);
        let arms = arena.list(&[ok, err]);
        let replacement = arena.push(original, Syntax::Match(branch, arms));
        arena.replace(site.node, replacement);
        file.intern_generated(&mut self.graph.names);
        Ok(())
    }
}

fn language_call(arena: &mut Arena, span: Span, argument: NodeId) -> NodeId {
    let member = arena.push(span, Syntax::Name);
    let segments = arena.list(&[member]);
    let function = arena.push(span, Syntax::Path(false, segments));
    let arguments = arena.list(&[argument]);
    arena.push(span, Syntax::Call(function, arguments))
}

fn variant_arm(arena: &mut Arena, variant: Span, value: Span, tail: NodeId) -> NodeId {
    let path = arena.push(variant, Syntax::Name);
    let binding = arena.push(
        value,
        Syntax::Binding {
            mutable: false,
            by_ref: false,
            name: value,
            subpattern: None,
        },
    );
    let fields = arena.list(&[binding]);
    let pattern = arena.push(
        variant,
        Syntax::Pattern(PatternFlavor::Variant, Some(path), fields),
    );
    arena.push(variant, Syntax::Arm(pattern, None, tail))
}
