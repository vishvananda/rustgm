use crate::syntax::items::GenericKind;
use crate::syntax::{BinaryOp, BoundConst, Children, TypeFlavor, UnaryOp};

use super::collect::{Phase, Resolver, Role, SOURCE_CONST_FEATURE_ERROR, Work};
use super::{
    Access, Binding, DefId, Definition, Error, FileId, Graph, HashMap, Key, Kind, ModuleId, NameId,
    Namespace, NodeId, Offset, Origin, ROOT, ROOT_SCOPE, Reference, Result, ScopeFlags, ScopeId,
    Site, Syntax, Target, load,
};

pub(super) mod alias_attributes;
mod assignment;
mod residuals;

#[derive(Clone, Copy)]
pub(super) enum ImplTargetEnum {
    Enum(DefId),
    NotEnum,
    Cycle,
    Budget,
}

#[derive(Clone, Copy)]
pub(super) enum Missing {
    Name(Namespace),
    Member(ScopeId, NameId),
    Private(Namespace, NameId),
    Ambiguous(Namespace, NameId),
    AboveRoot,
    AssociatedImport,
    External,
    Expansion(ScopeId),
}

#[derive(Clone, Copy)]
pub(super) enum Found {
    Binding(Binding),
    Associated(DefId),
    SelfConstructor(DefId),
    Scope(ScopeId),
}

impl Found {
    pub(super) fn scope(self, graph: &Graph) -> Option<ScopeId> {
        match self {
            Self::Scope(scope) => Some(scope),
            Self::Binding(binding) => graph.def(binding.def).members,
            Self::Associated(_) | Self::SelfConstructor(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Query {
    pub(super) scope: ScopeId,
    pub(super) namespace: Namespace,
    pub(super) context: u32,
    pub(super) absolute: bool,
    pub(super) importing: bool,
    pub(super) library_prefixes: bool,
}

impl Resolver {
    pub(super) fn node(&mut self, site: Site, scope: ScopeId, role: Role) -> Result {
        use Role::{Condition, Type, Value};

        let Some(site) = self.graph.unwrapped(site) else {
            return Ok(());
        };
        let file = site.file;
        let resolving = self.phase == Phase::Resolve;
        if matches!(role, Role::TypePattern) {
            self.type_pattern(site, scope);
            return Ok(());
        }
        if resolving && matches!(role, Role::Argument) {
            self.remember_expression_module(site, scope);
        }
        if !resolving
            && self.graph.has_source_sysroot()
            && self.lower_residual_syntax(site, scope)?
        {
            return Ok(());
        }
        match self.graph.syntax(site) {
            Syntax::Item(..) => self.work.push(Work::Item(site, scope, None)),
            Syntax::Name | Syntax::CrateRoot | Syntax::Applied(..) | Syntax::Path(..) => {
                if resolving {
                    self.reference_path(site, scope, role)?;
                }
                self.path_arguments(site, scope);
            }
            Syntax::Qualified(ty, trait_path, rest) => {
                if resolving
                    && (matches!(role, Role::Value)
                        || trait_path.is_none()
                            && matches!(role, Role::Type | Role::Argument)
                            && self.graph.expansion.is_some())
                {
                    self.graph.method_scopes.insert(site, scope);
                    self.maybe_library_method(site, rest, trait_path.is_none());
                }
                self.work
                    .push(Work::PathArguments(Site { file, node: rest }, scope));
                self.optional(file, trait_path, scope, Type);
                self.push(file, ty, scope, Type);
            }
            Syntax::Macro(..) => {
                if resolving {
                    self.graph.expansions.push(super::Expansion { site, scope });
                } else {
                    let flags = &mut self.graph.scopes[scope.index()].flags;
                    *flags = flags.with(ScopeFlags::EXPANSION);
                }
            }
            Syntax::Expansion(statements, tail) => {
                self.optional(file, tail, scope, role);
                let unit = self.graph.modules.file(file);
                if !resolving {
                    for node in unit
                        .arena
                        .children(statements)
                        .filter_map(|node| unit.unwrap(node))
                    {
                        if matches!(unit.arena.node(node).kind, Syntax::Item(..)) {
                            self.generated_items
                                .push(Work::Item(Site { file, node }, scope, None));
                        }
                    }
                }
                for node in unit
                    .arena
                    .children(statements)
                    .rev()
                    .filter_map(|node| unit.unwrap(node))
                {
                    if resolving || !matches!(unit.arena.node(node).kind, Syntax::Item(..)) {
                        self.work
                            .push(Work::Node(Site { file, node }, scope, Value));
                    }
                }
            }
            Syntax::Block(flavor, statements, tail) => {
                self.block_scope(site, scope, flavor, statements, tail);
            }
            Syntax::Let {
                super_let,
                pattern,
                ty,
                value,
                otherwise,
            } => {
                if super_let && resolving {
                    self.check_super_let_feature(site)?;
                }
                self.work.push(Work::Pattern(
                    Site {
                        file,
                        node: pattern,
                    },
                    scope,
                    Kind::Local,
                ));
                self.optional(file, otherwise, scope, Value);
                self.optional(file, value, scope, Value);
                self.optional(file, ty, scope, Type);
            }
            Syntax::LetCondition(pattern, value) => {
                self.work.push(Work::Pattern(
                    Site {
                        file,
                        node: pattern,
                    },
                    scope,
                    Kind::Local,
                ));
                self.push(file, value, scope, Value);
            }
            Syntax::If(condition, yes, no) => {
                let inner = self.region(site, scope, ScopeFlags::default());
                self.optional(file, no, scope, Value);
                self.push(file, yes, inner, Value);
                self.push(file, condition, inner, Condition);
            }
            Syntax::While(condition, body) => {
                let inner = self.region(site, scope, ScopeFlags::default());
                self.push(file, body, inner, Value);
                self.push(file, condition, inner, Condition);
            }
            Syntax::For(pattern, value, body) => {
                let inner = self.region(site, scope, ScopeFlags::default());
                self.push(file, body, inner, Value);
                self.work.push(Work::Pattern(
                    Site {
                        file,
                        node: pattern,
                    },
                    inner,
                    Kind::Local,
                ));
                self.push(file, value, scope, Value);
                if resolving {
                    self.external.for_loop.get_or_insert(site);
                    self.external.demand.assignment = true;
                }
            }
            Syntax::Match(value, arms) => {
                self.nodes(file, arms, scope, Value);
                self.push(file, value, scope, Value);
            }
            Syntax::Arm(pattern, guard, body) => {
                let inner = self.region(site, scope, ScopeFlags::default());
                self.push(file, body, inner, Value);
                self.optional(file, guard, inner, Condition);
                self.work.push(Work::Pattern(
                    Site {
                        file,
                        node: pattern,
                    },
                    inner,
                    Kind::Local,
                ));
            }
            Syntax::Closure {
                parameters,
                result,
                body,
                ..
            } => self.closure_scope(site, scope, parameters, result, body),
            Syntax::Label(span, body) => {
                let inner = self.region(site, scope, ScopeFlags::default());
                if resolving {
                    let name = self.span_name(file, span);
                    self.item_definition(
                        site,
                        inner,
                        Access::local(self.graph.scope(scope).module),
                        Kind::Label,
                        Namespace::Label,
                        name,
                        None,
                        true,
                    )?;
                }
                self.push(file, body, inner, Value);
            }
            Syntax::Break(label, value) => {
                if resolving && let Some(label) = label {
                    self.label_reference(site, scope, label)?;
                }
                self.optional(file, value, scope, Value);
            }
            Syntax::Continue(label) => {
                if resolving && let Some(label) = label {
                    self.label_reference(site, scope, label)?;
                }
            }
            Syntax::Yield(value) | Syntax::Return(value) => {
                self.optional(file, value, scope, Value);
            }
            Syntax::FunctionType(_)
            | Syntax::Bound(..)
            | Syntax::Where(..)
            | Syntax::Constraint(..) => {
                self.type_clause(site, scope, resolving)?;
            }
            Syntax::Variant(id) => {
                let variant = &self.graph.modules.file(file).arena.items.variants[id as usize];
                let (fields, discriminant) = (variant.fields, variant.discriminant);
                self.optional(file, discriminant, scope, Value);
                self.nodes(file, fields, scope, Type);
            }
            Syntax::Struct(path, fields, rest) => {
                self.optional(file, rest, scope, Value);
                self.nodes(file, fields, scope, Value);
                self.push(file, path, scope, Type);
            }
            Syntax::FieldDefinition(_, _, ty) | Syntax::RestrictedFieldDefinition(_, _, ty) => {
                self.push(file, ty, scope, Type);
            }
            Syntax::Type(flavor @ (TypeFlavor::Array | TypeFlavor::Pattern), list) => {
                self.type_with_value(file, scope, flavor, list)?;
            }
            kind @ (Syntax::Type(_, list)
            | Syntax::TraitType(_, list)
            | Syntax::PreciseCapture(list)) => {
                self.external.demand.assignment |=
                    matches!(kind, Syntax::Type(TypeFlavor::Ref | TypeFlavor::RefMut, _));
                self.graph.syntax_features.impl_traits |=
                    matches!(kind, Syntax::TraitType(true, _));
                self.graph.syntax_features.trait_objects |=
                    matches!(kind, Syntax::TraitType(false, _));
                self.nodes(file, list, scope, Type);
            }
            Syntax::Tuple(list) | Syntax::Array(list) => self.nodes(file, list, scope, Value),
            Syntax::StreamingStore(_, [first, second], _)
            | Syntax::AssemblyAssignment(first, second)
            | Syntax::CpuId([first, second], _) => {
                self.assembly_inputs(file, scope, [Some(first), Some(second)]);
            }
            Syntax::AssemblyOutputs(packet, outputs) => {
                self.nodes(file, outputs, scope, Value);
                self.push(file, packet, scope, Value);
            }
            Syntax::ScalarAssembly(_, inputs, _) => self.assembly_inputs(file, scope, inputs),
            Syntax::MaskedAssembly(_, inputs, _) | Syntax::FloatAssembly(_, inputs, _) => {
                self.assembly_inputs(file, scope, inputs);
            }
            Syntax::DivideWide(inputs, _) => self.assembly_inputs(file, scope, inputs.map(Some)),
            Syntax::MemoryAssembly(_, inputs, _)
            | Syntax::InlineAssembly(_, inputs)
            | Syntax::NakedAssembly(_, inputs)
            | Syntax::GlobalAssembly(_, inputs) => {
                self.resolve_assembly_inputs(site, scope, inputs, resolving);
            }
            Syntax::LayoutOffset(owner, _) => self.push(file, owner, scope, Type),
            Syntax::FieldRepresentation(owner, _) => self.field_representation(site, scope, owner),
            Syntax::Group(child) => self.push(file, child, scope, role),
            Syntax::Unary(op, child) => {
                self.external.demand.assignment |=
                    matches!(op, UnaryOp::Borrow | UnaryOp::BorrowMut);
                self.push(file, child, scope, Value);
            }
            Syntax::Loop(child)
            | Syntax::Statement(child, _)
            | Syntax::Field(child, _)
            | Syntax::FieldInit(_, child)
            | Syntax::TryBlock(child)
            | Syntax::ConstClosure(child)
            | Syntax::StreamingLoad(_, child) => self.push(file, child, scope, Value),
            Syntax::Binary(op, left, right) => {
                if op.kind == BinaryOp::Assign
                    && !resolving
                    && self.graph.expansion.is_some()
                    && self.lower_destructuring_assignment(site, scope, op, left, right)?
                {
                    return Ok(());
                }
                let role = self.binary_operand_role(site, op.kind, role);
                self.push(file, right, scope, role);
                self.push(file, left, scope, role);
            }
            Syntax::Index(left, right) | Syntax::Repeat(left, right) => {
                let right = Site { file, node: right };
                if resolving
                    && matches!(self.graph.syntax(site), Syntax::Repeat(..))
                    && !matches!(self.graph.syntax(right), Syntax::InferType)
                {
                    self.remember_expression_module(right, scope);
                }
                self.push(file, right.node, scope, Value);
                self.push(file, left, scope, Value);
            }
            Syntax::Cast(value, ty) => {
                self.push(file, ty, scope, Type);
                self.push(file, value, scope, Value);
            }
            Syntax::Range(inclusive, left, right) => {
                if resolving {
                    self.record_range_use(site, inclusive, left.is_some(), right.is_some());
                }
                self.optional(file, right, scope, Value);
                self.optional(file, left, scope, Value);
            }
            Syntax::PatternRange(left, right, _) => {
                self.optional(file, right, scope, Value);
                self.optional(file, left, scope, Value);
            }
            Syntax::Call(value, args) | Syntax::MethodCall(value, _, args) => {
                if resolving && let Syntax::MethodCall(_, name, _) = self.graph.syntax(site) {
                    self.graph.method_scopes.insert(site, scope);
                    self.record_library_method_name(site, name);
                }
                self.nodes(file, args, scope, Value);
                self.push(file, value, scope, Value);
            }
            Syntax::GenericMethodCall(value, method, args) => {
                if resolving {
                    self.graph.method_scopes.insert(site, scope);
                    if self.graph.expansion.is_some() {
                        let mut method = Site { file, node: method };
                        if let Syntax::Applied(name, ..) = self.graph.syntax(method) {
                            method.node = name;
                        }
                        if let Syntax::MethodName(name) = self.graph.syntax(method) {
                            self.record_library_method_name(site, name);
                        }
                    }
                }
                self.nodes(file, args, scope, Value);
                self.work
                    .push(Work::PathArguments(Site { file, node: method }, scope));
                self.push(file, value, scope, Value);
            }
            Syntax::Parameter(_, ty) => self.optional(file, ty, scope, Type),
            Syntax::Literal(_)
            | Syntax::InferType
            | Syntax::Wildcard
            | Syntax::NeverType
            | Syntax::RestPattern
            | Syntax::EmptyStatement
            | Syntax::Variadic
            | Syntax::MethodName(_)
            | Syntax::AssemblyWord(..)
            | Syntax::AssemblyPointer(_)
            | Syntax::AssemblyRegisterValue(_) => {}
            Syntax::Crate(_)
            | Syntax::Binding { .. }
            | Syntax::Attributed(..)
            | Syntax::DeferredLiteral(..)
            | Syntax::AssemblyArguments(..)
            | Syntax::AssemblyOperand(..)
            | Syntax::AssemblyValueOperand(..)
            | Syntax::Generic(_)
            | Syntax::UseTree(_)
            | Syntax::Pattern(..)
            | Syntax::ReferencePattern(..)
            | Syntax::StructPattern(..)
            | Syntax::PatternField(..)
            | Syntax::Receiver(..) => unreachable!("unexpected semantic node"),
        }
        Ok(())
    }

    fn resolve_assembly_inputs(
        &mut self,
        site: Site,
        scope: ScopeId,
        inputs: crate::syntax::Children,
        resolving: bool,
    ) {
        if resolving && matches!(self.graph.syntax(site), Syntax::GlobalAssembly(..)) {
            self.global_assembly.push((site, scope));
        }
        self.nodes(site.file, inputs, scope, Role::Value);
    }

    fn check_super_let_feature(&self, site: Site) -> Result<()> {
        if let Some(expansion) = &self.graph.expansion
            && !self.graph.requests_feature("super_let")
            && !expansion.permits_feature(
                site.file,
                self.graph.modules.file(site.file).span(site.node).start,
                "super_let",
            )
        {
            return Err(self.graph.error(site, "super let requires super_let"));
        }
        Ok(())
    }

    fn type_clause(&mut self, site: Site, scope: ScopeId, resolving: bool) -> Result {
        use Role::Type;
        use Syntax::{Bound, Constraint, FunctionType, Where};
        let file = site.file;
        match self.graph.syntax(site) {
            FunctionType(id) => {
                let fun = &self.graph.modules.file(file).arena.items.function_types[id as usize];
                let (binders, parameters, result) = (fun.binders, fun.parameters, fun.result);
                let inner = if let Some(binders) = binders {
                    let inner = self.region(site, scope, ScopeFlags::default());
                    if !resolving {
                        self.declare_generics(file, binders, inner)?;
                    }
                    self.work.push(Work::Generics(site, inner, binders));
                    inner
                } else {
                    scope
                };
                self.optional(file, result, inner, Type);
                self.nodes(file, parameters, inner, Type);
            }
            Bound(_, binders, path, constant) => {
                self.bound(site, scope, binders, path, constant)?;
            }
            Where(binders, subject, bounds) => {
                let inner = if let Some(binders) = binders {
                    let inner = self.region(site, scope, ScopeFlags::QUANTIFIED);
                    if !resolving {
                        self.declare_generics(file, binders, inner)?;
                    }
                    inner
                } else {
                    scope
                };
                self.nodes(file, bounds, inner, Type);
                self.push(file, subject, inner, Type);
                if let Some(binders) = binders {
                    self.work.push(Work::Generics(site, inner, binders));
                }
            }
            Constraint(member, equals, bounds) => {
                self.constraint(site, scope, member, equals, bounds);
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn assembly_inputs<const N: usize>(
        &mut self,
        file: FileId,
        scope: ScopeId,
        inputs: [Option<NodeId>; N],
    ) {
        for input in inputs.into_iter().rev() {
            self.optional(file, input, scope, Role::Value);
        }
    }

    fn record_range_use(&mut self, site: Site, inclusive: bool, start: bool, end: bool) {
        if self.graph.has_source_sysroot() {
            if let Some(form) = super::source_bindings::RangeForm::written(inclusive, start, end) {
                self.graph.source_range_uses |= form.mask();
            }
        } else if !inclusive && start && end {
            self.external.range_site.get_or_insert(site);
        }
    }

    fn type_with_value(
        &mut self,
        file: FileId,
        scope: ScopeId,
        kind: TypeFlavor,
        parts: Children,
    ) -> Result {
        let mut children = self.graph.modules.file(file).arena.children(parts);
        let base = children
            .next()
            .ok_or(super::Missing("base of type with value"))?;
        let value = children.next();
        drop(children);
        if matches!(kind, TypeFlavor::Array) {
            let count = value.ok_or(super::Missing("array length expression"))?;
            if self.phase == Phase::Resolve {
                let count = Site { file, node: count };
                self.remember_expression_module(count, scope);
                self.graph.type_level_const_queries |= !matches!(
                    self.graph.syntax(count),
                    Syntax::Literal(_) | Syntax::InferType
                );
            }
            self.push(file, count, scope, Role::Value);
        } else {
            self.optional(file, value, scope, Role::TypePattern);
        }
        self.push(file, base, scope, Role::Type);
        Ok(())
    }

    fn type_pattern(&mut self, site: Site, scope: ScopeId) {
        let file = site.file;
        match self.graph.syntax(site) {
            Syntax::Pattern(crate::syntax::PatternFlavor::Or, _, children) => {
                self.nodes(file, children, scope, Role::TypePattern);
            }
            Syntax::Group(child) | Syntax::Expansion(_, Some(child)) => {
                self.push(file, child, scope, Role::TypePattern);
            }
            Syntax::PatternRange(left, right, _) => {
                for node in [right, left].into_iter().flatten() {
                    let bound = Site { file, node };
                    if self.phase == Phase::Resolve
                        && !matches!(
                            self.graph.syntax(bound),
                            Syntax::Literal(_) | Syntax::Unary(UnaryOp::Negate, _)
                        )
                    {
                        self.remember_expression_module(bound, scope);
                        self.graph.type_level_const_queries = true;
                    }
                    self.push(file, node, scope, Role::Value);
                }
            }
            _ => {}
        }
    }

    fn record_library_method_name(&mut self, site: Site, name: crate::source::Span) {
        if self.graph.expansion.is_none() {
            return;
        }
        if self.graph.bootstrap_library()
            && self.graph.slice_length.is_none()
            && self.is_slice_length_name(site.file, name)
        {
            self.record_slice_length(site);
        }
        let word = self.graph.modules.file(site.file).source.spelling(name);
        if let Some(members) = self.graph.source_inherent_members.as_mut()
            && !members.root_used
            && let Some(name) = self.graph.names.find_spelling(word)
        {
            members.root_used = members.root_methods.binary_search(&name).is_ok();
        }
        if !self.graph.source_slice_method_use
            && self
                .graph
                .role(super::source_bindings::Role::SliceLen)
                .is_some()
            && self
                .graph
                .source_slice_method_names
                .as_ref()
                .is_none_or(|names| {
                    self.graph
                        .names
                        .find_spelling(word)
                        .is_some_and(|name| names.binary_search(&name).is_ok())
                })
        {
            self.graph.source_slice_method_use = true;
        }
        if matches!(word, "iter" | "iter_mut" | "r#iter" | "r#iter_mut") {
            self.external.slice_method_site.get_or_insert(site);
        }
        if matches!(word, "add" | "r#add") {
            self.external.demand.pointer_add = true;
        }
        if matches!(word, "clone" | "r#clone") {
            self.external.demand.clone_method = true;
        }
        if let Some(method) =
            super::external::ComparisonMethod::named(word.strip_prefix("r#").unwrap_or(word))
        {
            self.demand_comparison(site, method.owner());
        }
    }

    fn bound(
        &mut self,
        site: Site,
        scope: ScopeId,
        binders: Option<Children>,
        path: NodeId,
        constant: BoundConst,
    ) -> Result {
        if self.gate_source_const_traits
            && constant != BoundConst::None
            && !self.graph.const_trait_permission(site)
        {
            return Err(self.graph.error(site, SOURCE_CONST_FEATURE_ERROR));
        }
        let inner = self.region(site, scope, ScopeFlags::quantified(binders.is_some()));
        self.push(site.file, path, inner, Role::Type);
        if let Some(binders) = binders {
            if self.phase == Phase::Collect {
                self.declare_generics(site.file, binders, inner)?;
            }
            self.work.push(Work::Generics(site, inner, binders));
        }
        Ok(())
    }

    fn binary_operand_role(&mut self, site: Site, op: BinaryOp, role: Role) -> Role {
        if self.phase == Phase::Resolve {
            self.record_assignment_operator(op, site);
        }
        match op {
            BinaryOp::Eq | BinaryOp::Ne => self.external.comparison |= 1,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                self.external.comparison |= 2;
            }
            _ => {}
        }
        if op == BinaryOp::And && matches!(role, Role::Condition) {
            Role::Condition
        } else {
            Role::Value
        }
    }

    fn maybe_library_method(&mut self, site: Site, mut name: NodeId, inherent: bool) {
        if self.graph.expansion.is_none() {
            return;
        }
        let file = self.graph.modules.file(site.file);
        loop {
            match file.arena.node(name).kind {
                Syntax::Path(_, segments) => {
                    let Some(last) = file.arena.children(segments).next_back() else {
                        return;
                    };
                    name = last;
                }
                Syntax::Applied(head, ..) => name = head,
                Syntax::Name => {
                    let span = file.span(name);
                    if inherent {
                        self.record_library_method_name(site, span);
                    } else {
                        match file.source.spelling(span) {
                            "clone" | "r#clone" => self.external.demand.clone_method = true,
                            "add" | "r#add" => self.reserve_pointer_add_members(),
                            _ => {}
                        }
                    }
                    return;
                }
                _ => return,
            }
        }
    }

    fn is_slice_length_name(&self, file: FileId, span: crate::source::Span) -> bool {
        matches!(
            self.graph.modules.file(file).source.spelling(span),
            "len" | "r#len"
        )
    }

    pub(super) fn generics(&mut self, site: Site, scope: ScopeId, list: Children) -> Result {
        let file = site.file;
        let len = self.graph.modules.file(file).arena.children(list).len();
        for index in (0..len).rev() {
            let node = self
                .graph
                .modules
                .file(file)
                .arena
                .child_at(list, index)
                .ok_or(crate::source::Missing("syntax child"))?;
            let Some(site) = self.graph.unwrapped(Site { file, node }) else {
                continue;
            };
            let Syntax::Generic(id) = self.graph.syntax(site) else {
                unreachable!()
            };
            let generic = &self.graph.modules.file(file).arena.items.generics[id as usize];
            let (default, bounds, ty, kind) =
                (generic.default, generic.bounds, generic.ty, generic.kind);
            if let Some(default) = default {
                if self.phase == Phase::Resolve && matches!(kind, GenericKind::Const) {
                    self.remember_expression_module(
                        Site {
                            file,
                            node: default,
                        },
                        scope,
                    );
                }
                let role = match kind {
                    GenericKind::Const => Role::Value,
                    _ => Role::Type,
                };
                self.work.push(Work::Default(site, default, scope, role));
            }
            self.nodes(file, bounds, scope, Role::Type);
            self.optional(file, ty, scope, Role::Type);
        }
        Ok(())
    }

    fn remember_expression_module(&mut self, site: Site, scope: ScopeId) {
        let module = self.graph.scope(scope).module;
        if module != ROOT
            && !matches!(
                self.graph.syntax(site),
                Syntax::Literal(_) | Syntax::InferType
            )
        {
            self.graph.expression_modules.insert(site, module);
        }
    }

    fn field_representation(&mut self, site: Site, scope: ScopeId, owner: NodeId) {
        if self.phase == Phase::Resolve {
            self.remember_expression_module(site, scope);
            // A field representation needs declaration ordinals while aliases
            // and other annotations are still being checked.
            self.graph.type_level_const_queries = true;
        }
        self.push(site.file, owner, scope, Role::Type);
    }

    pub(super) fn path_arguments(&mut self, site: Site, scope: ScopeId) {
        match self.graph.syntax(site) {
            Syntax::Applied(_, params, result, _) => {
                self.optional(site.file, result, scope, Role::Type);
                self.nodes(site.file, params, scope, Role::Argument);
            }
            Syntax::Path(_, segments) => {
                for node in self
                    .graph
                    .modules
                    .file(site.file)
                    .arena
                    .children(segments)
                    .rev()
                {
                    if matches!(
                        self.graph.modules.file(site.file).arena.node(node).kind,
                        Syntax::Applied(..)
                    ) {
                        self.work.push(Work::PathArguments(
                            Site {
                                file: site.file,
                                node,
                            },
                            scope,
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    fn constraint(
        &mut self,
        site: Site,
        scope: ScopeId,
        member: NodeId,
        value: Option<NodeId>,
        bounds: Children,
    ) {
        self.nodes(site.file, bounds, scope, Role::Type);
        self.optional(site.file, value, scope, Role::Type);
        self.work.push(Work::PathArguments(
            Site {
                file: site.file,
                node: member,
            },
            scope,
        ));
    }

    pub(super) fn span_name(&mut self, file: FileId, span: crate::source::Span) -> NameId {
        self.graph
            .names
            .intern(self.graph.modules.file(file).source.spelling(span))
    }

    fn label_reference(
        &mut self,
        site: Site,
        scope: ScopeId,
        label: crate::source::Span,
    ) -> Result {
        let name = self.span_name(site.file, label);
        let query = Query {
            scope,
            namespace: Namespace::Label,
            context: 0,
            absolute: false,
            importing: false,
            library_prefixes: false,
        };
        let target = if self.graph.expansion.is_some() {
            self.graph
                .hygienic_name(scope, name, Namespace::Label, site.file, label.start)
                .map(Found::Binding)
                .ok_or(Missing::Name(Namespace::Label))
        } else {
            self.lookup_path(query, &[name], |_| {})
        }
        .map_err(|_| self.graph.error(site, "unresolved label"))?;
        self.reference(site, scope, Namespace::Label, target);
        Ok(())
    }

    fn generated_body(&mut self, site: Site, scope: ScopeId, kind: Kind) {
        let name = self.graph.names.intern("_");
        self.graph.new_def(Definition {
            name,
            scope,
            access: Access::local(self.graph.scope(scope).module),
            site: Some(site),
            members: None,
            namespace: Namespace::Value,
            kind,
        });
    }

    fn block_scope(
        &mut self,
        site: Site,
        parent: ScopeId,
        flavor: crate::syntax::BlockFlavor,
        statements: Children,
        tail: Option<NodeId>,
    ) {
        use crate::syntax::BlockFlavor;
        let generated = match flavor {
            BlockFlavor::Async | BlockFlavor::AsyncMove => Some(Kind::AsyncBlock),
            BlockFlavor::Gen | BlockFlavor::GenMove => Some(Kind::GeneratorBlock),
            _ => None,
        };
        let flags = generated.map_or(ScopeFlags::default(), |_| ScopeFlags::CLOSURE);
        let scope = self.region(site, parent, flags);
        if let Some(kind) = generated
            && self.phase == Phase::Collect
        {
            self.generated_body(site, scope, kind);
        }
        self.optional(site.file, tail, scope, Role::Value);
        self.nodes(site.file, statements, scope, Role::Value);
    }

    fn closure_scope(
        &mut self,
        site: Site,
        scope: ScopeId,
        parameters: Children,
        result: Option<NodeId>,
        body: NodeId,
    ) {
        self.external.demand.assignment = true;
        let inner = self.region(site, scope, ScopeFlags::CLOSURE);
        if self.phase == Phase::Collect && self.graph.is_coroutine_closure(site) {
            self.generated_body(site, inner, Kind::GeneratorBlock);
        }
        self.push(site.file, body, inner, Role::Value);
        self.schedule_pattern_install(inner, Kind::Parameter);
        self.optional(site.file, result, inner, Role::Type);
        self.work.push(Work::Parameters(site, inner, parameters));
    }

    pub(super) fn reference_path(&mut self, site: Site, scope: ScopeId, role: Role) -> Result {
        if let Some(def) = self.optional_environment_constructor(site) {
            self.reference(
                site,
                scope,
                self.graph.def(def).namespace,
                Found::Binding(Self::fallback(def)),
            );
            return Ok(());
        }
        let file = self.graph.modules.file(site.file);
        let offset = file.span(site.node).start;
        if let Some(role) = self
            .graph
            .expansion
            .as_ref()
            .and_then(|expansion| expansion.language_names.get(&(site.file, offset)))
            .copied()
        {
            let namespace = if matches!(self.graph.syntax(site), Syntax::Path(..))
                || role == super::source_bindings::Role::PanicFmt
                || role.question_mark_item()
            {
                Namespace::Value
            } else {
                Namespace::Type
            };
            let role =
                if role == super::source_bindings::Role::Clone && namespace == Namespace::Value {
                    super::source_bindings::Role::CloneFn
                } else {
                    role
                };
            let def = self.graph.role(role).ok_or_else(|| {
                let message = if matches!(
                    role,
                    super::source_bindings::Role::FormatArgument
                        | super::source_bindings::Role::FormatArguments
                ) {
                    "formatting macro requires its source language type"
                } else if role == super::source_bindings::Role::PanicFmt {
                    "assertion macro requires the source panic_fmt function"
                } else if role.question_mark_item() {
                    "question mark requires its source Try methods and ControlFlow variants"
                } else {
                    "builtin derive requires its language trait"
                };
                self.graph.error(site, message)
            })?;
            self.reference(site, scope, namespace, Found::Binding(Self::fallback(def)));
            return Ok(());
        }
        let mut names = std::mem::take(&mut self.path_scratch);
        let absolute = append_path(file, site.node, &mut names);
        let lifetime = matches!(file.arena.node(site.node).kind, Syntax::Name)
            && file.source.spelling(file.span(site.node)).starts_with('\'');
        let mut namespace = if lifetime {
            Namespace::Lifetime
        } else if matches!(role, Role::Type | Role::Argument) {
            Namespace::Type
        } else {
            Namespace::Value
        };
        if lifetime && matches!(self.graph.names.get(names[0]), "static" | "_") {
            names.clear();
            self.path_scratch = names;
            return Ok(());
        }
        let context = if self.graph.names.get(names[0]) == "Self" {
            0
        } else {
            self.graph
                .item_context_at(site.file, path_part_offset(file, site.node, false))
        };
        if namespace == Namespace::Type || names.len() > 1 || absolute {
            self.prepare_extern_path(site, scope, &names, absolute, None);
        }
        let query = Query {
            scope,
            namespace,
            context,
            absolute,
            importing: false,
            library_prefixes: self.graph.check_library_prefixes && names.len() > 1,
        };
        let context_binding = if namespace == Namespace::Value && !absolute && names.len() == 1 {
            self.graph
                .hygienic_name(scope, names[0], namespace, site.file, offset)
        } else {
            None
        };
        self.library_path.clear();
        let mut found = match context_binding {
            Some(binding) => Ok(Found::Binding(binding)),
            None => self.lookup_path(query, &names, |_| {}),
        };
        if (matches!(role, Role::Argument)
            || matches!(role, Role::Type) && self.graph.expansion.is_some())
            && names.len() == 1
            && !absolute
            && matches!(found, Err(Missing::Name(Namespace::Type)))
            && let Ok((Some(binding), _)) = self.lexical_item(
                Query {
                    namespace: Namespace::Value,
                    ..query
                },
                names[0],
                |_| {},
            )
            && (self.graph.def(binding.def).kind == Kind::Generic
                || matches!(role, Role::Argument)
                    && self.graph.def(binding.def).kind == Kind::Const)
        {
            namespace = Namespace::Value;
            found = self
                .check_access(binding, self.graph.scope(scope).module, namespace, names[0])
                .map(Found::Binding);
        }
        names.clear();
        self.path_scratch = names;
        match found {
            Ok(found) => {
                self.graph
                    .library_prefixes
                    .extend(self.library_path.drain(..).map(|def| (site, def)));
                if let (Some((generic, owner)), Found::Binding(binding)) =
                    (self.generic_default, found)
                {
                    let def = self.graph.def(binding.def);
                    if def.scope == owner
                        && def.kind == Kind::Generic
                        && def
                            .site
                            .is_some_and(|site| site.node.index() >= generic.node.index())
                    {
                        return Err(self.graph.error(
                            generic,
                            "generic default references a parameter not yet declared",
                        ));
                    }
                }
                if namespace == Namespace::Value
                    && let Found::Associated(owner) = found
                    && let Syntax::Path(_, segments) = self.graph.syntax(site)
                {
                    let member = self
                        .graph
                        .modules
                        .file(site.file)
                        .arena
                        .children(segments)
                        .next_back();
                    if let Some(member) = member {
                        self.maybe_library_method(
                            site,
                            member,
                            self.graph.def(owner).kind == Kind::Alias,
                        );
                        self.reserve_slice_clone_prefix(
                            owner,
                            Site {
                                file: site.file,
                                node: member,
                            },
                        );
                    }
                }
                self.reference(site, scope, namespace, found);
            }
            Err(Missing::Expansion(owner)) => {
                let target = Target::PendingExpansion(owner);
                self.graph.references.push(Reference {
                    site,
                    scope,
                    target,
                    namespace,
                });
            }
            Err(error) => return Err(self.lookup_error(site, error)),
        }
        Ok(())
    }

    pub(super) fn reference(
        &mut self,
        site: Site,
        scope: ScopeId,
        namespace: Namespace,
        found: Found,
    ) {
        let target = match found {
            Found::Binding(binding) => {
                self.record_library_value_reference(site, binding.def);
                Target::Def(binding.def)
            }
            Found::Associated(def) => Target::Associated(def),
            Found::SelfConstructor(def) => Target::SelfConstructor(def),
            Found::Scope(_) => return,
        };
        self.graph.references.push(Reference {
            site,
            scope,
            target,
            namespace,
        });
    }

    pub(super) fn lookup_error(&self, site: Site, error: Missing) -> Error {
        let message = match error {
            Missing::Name(ns) => format!("unresolved {} name", ns.label()),
            Missing::Member(scope, name) => {
                if self
                    .graph
                    .metadata
                    .as_ref()
                    .is_some_and(|m| m.hidden_value(&self.graph, scope, name))
                {
                    format!("private value name `{}`", self.graph.names.get(name))
                } else {
                    "unresolved value name".into()
                }
            }
            Missing::Private(ns, name) => format!(
                "private {} name `{}`",
                ns.label(),
                self.graph.names.get(name)
            ),
            Missing::Ambiguous(ns, name) => format!(
                "ambiguous {} name `{}`",
                ns.label(),
                self.graph.names.get(name)
            ),
            Missing::AboveRoot => "super escapes crate root".into(),
            Missing::AssociatedImport => "associated items cannot be imported".into(),
            Missing::External => "external-crate paths require external metadata".into(),
            Missing::Expansion(_) => "unresolved name after expansion".into(),
        };
        self.graph.error(site, message)
    }

    pub(super) fn lookup_path(
        &mut self,
        query: Query,
        names: &[NameId],
        mut watch: impl FnMut(Key),
    ) -> std::result::Result<Found, Missing> {
        self.lookup_path_inner(query, names, &mut watch)
    }

    fn lookup_path_inner(
        &mut self,
        query: Query,
        names: &[NameId],
        watch: &mut dyn FnMut(Key),
    ) -> std::result::Result<Found, Missing> {
        let Query {
            scope,
            namespace,
            context,
            absolute,
            importing,
            ..
        } = query;
        let module = self.graph.scope(scope).module;
        let missing = Missing::Name(namespace);
        let mut pending = None;
        let (&first, rest) = names.split_first().ok_or(missing)?;
        let head = self.graph.names.get(first);
        let primitive = (!absolute
            && (!importing
                || self.graph.expansion.is_some()
                    && (!rest.is_empty() || self.graph.has_source_sysroot())))
        .then(|| self.primitives.get(&first).copied())
        .flatten();
        if head == "Self"
            && namespace == Namespace::Value
            && rest.is_empty()
            && !importing
            && !absolute
        {
            if let Some(binding) =
                self.lexical(scope, first, Namespace::Type, false, &mut *watch)?
            {
                return Ok(Found::SelfConstructor(binding.def));
            }
            let mut parent = Some(scope);
            while let Some(scope) = parent {
                let region = self.graph.scope(scope);
                if region.flags.has(ScopeFlags::ASSOCIATED)
                    && let Some(binding) = self.graph.binding(Key {
                        context: 0,
                        scope,
                        name: first,
                        namespace: Namespace::Type,
                    })
                {
                    return Ok(Found::SelfConstructor(binding.def));
                }
                parent = region.parent;
            }
        }
        let qualifier = !absolute && (!rest.is_empty() || importing);
        let path_module = if qualifier && matches!(head, "self" | "super") && context != 0 {
            self.graph
                .item_definition_scope(context)
                .map_or(module, |(scope, _)| self.graph.scope(scope).module)
        } else {
            module
        };
        let (base, rest, primitive) = match head {
            head if qualifier
                && let Some(krate) = super::expansion::imported::crate_index(head) =>
            {
                let root = self
                    .graph
                    .metadata
                    .as_ref()
                    .and_then(|inputs| inputs.macro_root(krate))
                    .ok_or(missing)?;
                (
                    Found::Scope(self.graph.def(root).members.ok_or(missing)?),
                    rest,
                    None,
                )
            }
            "crate" | "$crate" if qualifier => (
                Found::Scope(
                    self.graph
                        .imported_macro_scope(context, None)
                        .unwrap_or(ROOT_SCOPE),
                ),
                rest,
                None,
            ),
            "self" | "super" if qualifier => {
                let additional = rest
                    .iter()
                    .take_while(|&&name| self.graph.names.get(name) == "super")
                    .count();
                let parents = additional + usize::from(head == "super");
                if parents == 0 {
                    let scope = self
                        .graph
                        .imported_macro_scope(context, Some(0))
                        .or(self.graph.modules.get(path_module).scope)
                        .ok_or(missing)?;
                    (Found::Scope(scope), rest, None)
                } else {
                    let target = if self.graph.imported_macro_scope(context, None).is_some() {
                        self.graph.imported_macro_scope(context, Some(parents))
                    } else {
                        self.graph
                            .module_ancestors(path_module)
                            .nth(parents)
                            .and_then(|module| self.graph.modules.get(module).scope)
                    }
                    .ok_or(Missing::AboveRoot)?;
                    (Found::Scope(target), &rest[additional..], None)
                }
            }
            _ => {
                // Before 2018 a bare use path starts at the crate root, as
                // does an absolute path. Explicit self/super qualifiers have
                // already been handled above. No extern prelude is searched.
                let legacy_root = self.graph.edition() == crate::edition::Edition::E2015
                    && (absolute || importing);
                // From 2018 the head of `::name` is a crate. Before, it is an
                // item of the crate root in the namespace the path requests.
                let head_ns = if rest.is_empty() && (!absolute || legacy_root) {
                    namespace
                } else {
                    Namespace::Type
                };
                let (found, prelude_module) = if legacy_root {
                    let root = self.lexical_in(
                        ROOT_SCOPE,
                        first,
                        head_ns,
                        importing,
                        context,
                        &mut *watch,
                    )?;
                    (root.or_else(|| self.legacy_injected(head_ns, first)), ROOT)
                } else if absolute {
                    if head_ns == Namespace::Type
                        && (!rest.is_empty() || namespace == Namespace::Type)
                    {
                        (self.extern_head(module, first, true), module)
                    } else {
                        (None, module)
                    }
                } else {
                    let (binding, found_scope) = self.lexical_item(
                        Query {
                            namespace: head_ns,
                            ..query
                        },
                        first,
                        |key| {
                            watch(key);
                            if !importing
                                && pending.is_none()
                                && self.graph.scope(key.scope).flags.has(ScopeFlags::EXPANSION)
                            {
                                pending = Some(key.scope);
                            }
                        },
                    )?;
                    (binding, self.graph.scope(found_scope).module)
                };
                let found = match found {
                    Some(binding) => binding,
                    None if legacy_root => return Err(missing),
                    None if absolute => return Err(Missing::External),
                    None => {
                        if let Some(def) = primitive.filter(|_| head_ns == Namespace::Type) {
                            Self::fallback(def)
                        } else {
                            let external = if head_ns != Namespace::Type {
                                None
                            } else if importing {
                                self.extern_head(prelude_module, first, false)
                            } else if !rest.is_empty() {
                                self.extern_head(prelude_module, first, false)
                                    .or_else(|| self.prelude_head(prelude_module, first))
                            } else {
                                self.prelude_head(prelude_module, first)
                            };
                            external
                                .or_else(|| {
                                    self.expanded_prelude_head(
                                        prelude_module,
                                        first,
                                        head_ns,
                                        &mut *watch,
                                    )
                                })
                                .ok_or_else(|| pending.map_or(missing, Missing::Expansion))?
                        }
                    }
                };
                let binding = self.check_access(
                    found,
                    if rest.is_empty() {
                        module
                    } else {
                        prelude_module
                    },
                    head_ns,
                    first,
                )?;
                let definition = self.graph.def(binding.def);
                let fallback = primitive.filter(|_| definition.kind == Kind::Module);
                if rest.is_empty()
                    && !importing
                    && namespace == Namespace::Type
                    && let Some(def) = fallback
                {
                    return Ok(Found::Binding(Self::fallback(def)));
                }
                (Found::Binding(binding), rest, fallback)
            }
        };
        self.lookup_path_members(query, base, rest, primitive, path_module, watch)
    }

    fn lookup_path_members(
        &mut self,
        query: Query,
        mut base: Found,
        rest: &[NameId],
        primitive: Option<DefId>,
        path_module: ModuleId,
        watch: &mut dyn FnMut(Key),
    ) -> std::result::Result<Found, Missing> {
        let Query {
            scope,
            namespace,
            context,
            importing,
            library_prefixes,
            ..
        } = query;
        let module = self.graph.scope(scope).module;
        let missing = Missing::Name(namespace);
        if rest.is_empty() {
            return Ok(base);
        }
        for (index, &name) in rest.iter().enumerate() {
            let ns = if index + 1 == rest.len() {
                namespace
            } else {
                Namespace::Type
            };
            let (member_scope, associated) = match base {
                Found::Binding(binding) => {
                    let def = self.graph.def(binding.def);
                    if library_prefixes && self.graph.unstable_library_item(binding.def) {
                        self.library_path.push(binding.def);
                    }
                    if def.kind == Kind::ExternCrate && def.members.is_none() {
                        return Err(Missing::External);
                    }
                    if importing
                        && !matches!(def.kind, Kind::Module | Kind::Enum | Kind::ExternCrate)
                    {
                        return Err(if def.kind == Kind::Primitive {
                            Missing::AssociatedImport
                        } else {
                            missing
                        });
                    }
                    let type_directed = !importing
                        && matches!(
                            def.kind,
                            Kind::Primitive
                                | Kind::Struct
                                | Kind::Enum
                                | Kind::Trait
                                | Kind::Alias
                                | Kind::Generic
                                | Kind::SelfType
                                | Kind::ForeignType
                                | Kind::Variant
                                | Kind::BuiltinTrait
                        );
                    let members = if def.kind == Kind::ForeignType
                        || def.kind == Kind::Struct && def.site.is_some()
                    {
                        None
                    } else {
                        def.members
                    };
                    (members, type_directed.then_some(binding.def))
                }
                Found::Scope(scope) => (Some(scope), None),
                Found::Associated(_) | Found::SelfConstructor(_) => unreachable!(),
            };
            let binding = if let Some(scope) = member_scope {
                let key = Key {
                    context: 0,
                    scope,
                    name,
                    namespace: ns,
                };
                let contextual = Key { context, ..key };
                if context != 0 {
                    watch(contextual);
                }
                watch(key);
                self.external_member(key);
                let member = |key| {
                    self.graph
                        .binding(key)
                        .filter(|binding| self.graph.def(binding.def).kind != Kind::Generic)
                };
                let local = if context == 0 {
                    member(key)
                } else {
                    member(contextual).or_else(|| member(key))
                };
                let found = if scope == ROOT_SCOPE && local.is_none() {
                    self.legacy_injected(ns, name)
                } else {
                    local
                };
                if let Some(binding) = found {
                    if let Some(owner) =
                        associated.filter(|&owner| self.graph.def(owner).kind == Kind::SelfType)
                        && self.impl_target_has_variant(owner, name, ns, watch)?
                    {
                        None
                    } else {
                        Some(binding)
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(binding) = binding {
                let lookup_module = if index + 1 == rest.len() {
                    module
                } else {
                    path_module
                };
                base = Found::Binding(self.check_access(binding, lookup_module, ns, name)?);
            } else if let Some(def) = associated.or(primitive.filter(|_| index == 0)) {
                return Ok(Found::Associated(def));
            } else if !importing
                && let Some(scope) = member_scope
                && self.graph.scope(scope).flags.has(ScopeFlags::EXPANSION)
            {
                return Err(Missing::Expansion(scope));
            } else if !importing
                && ns == Namespace::Value
                && self.graph.compact_layout()
                && let Some(scope) = member_scope
            {
                return Err(Missing::Member(scope, name));
            } else {
                return Err(missing);
            }
        }
        Ok(base)
    }

    fn impl_target_has_variant(
        &mut self,
        self_def: DefId,
        name: NameId,
        ns: Namespace,
        watch: &mut dyn FnMut(Key),
    ) -> std::result::Result<bool, Missing> {
        let target = self.resolve_impl_target_enum(self_def, watch)?;
        let ImplTargetEnum::Enum(enum_def) = target else {
            return Ok(false);
        };
        let Some(members) = self.graph.def(enum_def).members else {
            return Ok(false);
        };
        let key = Key {
            context: 0,
            scope: members,
            name,
            namespace: ns,
        };
        watch(key);
        self.external_member(key);
        if self
            .graph
            .binding(key)
            .is_some_and(|variant| self.graph.def(variant.def).kind == Kind::Variant)
        {
            return Ok(true);
        }
        if self.graph.scope(members).flags.has(ScopeFlags::EXPANSION) {
            return Err(Missing::Expansion(members));
        }
        Ok(false)
    }

    fn resolve_impl_target_enum(
        &mut self,
        self_def: DefId,
        watch: &mut dyn FnMut(Key),
    ) -> std::result::Result<ImplTargetEnum, Missing> {
        if let Some(&cached) = self.impl_target_enums.get(&self_def) {
            return Ok(cached);
        }
        let def = self.graph.def(self_def);
        let Some(site) = def.site else {
            self.impl_target_enums
                .insert(self_def, ImplTargetEnum::NotEnum);
            return Ok(ImplTargetEnum::NotEnum);
        };
        let Some(crate::syntax::items::ItemKind::Impl { target, .. }) =
            self.graph.item_kind_at(site)
        else {
            self.impl_target_enums
                .insert(self_def, ImplTargetEnum::NotEnum);
            return Ok(ImplTargetEnum::NotEnum);
        };
        let mut current = Site {
            file: site.file,
            node: *target,
        };
        let mut scope = def.scope;
        let mut names = Vec::new();
        let mut visited = crate::fasthash::HashSet::default();
        visited.insert(self_def);
        let budget = self.graph.definitions.len().max(1);
        let mut steps = 0usize;
        let resolved = loop {
            let Some(unwrapped) = self.graph.unwrapped(current) else {
                break ImplTargetEnum::NotEnum;
            };
            let file = self.graph.modules.file(unwrapped.file);
            if !matches!(
                file.arena.node(unwrapped.node).kind,
                Syntax::Name | Syntax::CrateRoot | Syntax::Applied(..) | Syntax::Path(..)
            ) {
                break ImplTargetEnum::NotEnum;
            }
            names.clear();
            let absolute = append_path(file, unwrapped.node, &mut names);
            if names.is_empty() {
                break ImplTargetEnum::NotEnum;
            }
            let context = if self.graph.names.get(names[0]) == "Self" {
                0
            } else {
                self.graph.item_context_at(
                    unwrapped.file,
                    path_part_offset(file, unwrapped.node, false),
                )
            };
            let query = Query {
                scope,
                namespace: Namespace::Type,
                context,
                absolute,
                importing: false,
                library_prefixes: false,
            };
            let found = match self.lookup_path_inner(query, &names, watch) {
                Ok(Found::Binding(found)) => found,
                Err(Missing::Expansion(pending)) => return Err(Missing::Expansion(pending)),
                Ok(_) | Err(_) => break ImplTargetEnum::NotEnum,
            };
            let target_def = self.graph.def(found.def);
            match target_def.kind {
                Kind::Enum => break ImplTargetEnum::Enum(found.def),
                Kind::Alias => {
                    if !visited.insert(found.def) {
                        break ImplTargetEnum::Cycle;
                    }
                    if steps >= budget {
                        break ImplTargetEnum::Budget;
                    }
                    steps += 1;
                    if let Some(alias_site) = target_def.site {
                        let Some(crate::syntax::items::ItemKind::TypeAlias(_, Some(rhs))) =
                            self.graph.item_kind_at(alias_site)
                        else {
                            break ImplTargetEnum::NotEnum;
                        };
                        current = Site {
                            file: alias_site.file,
                            node: *rhs,
                        };
                        scope = target_def.scope;
                    } else if let Some(enum_def) = self.graph.imported_alias_enum(found.def) {
                        break ImplTargetEnum::Enum(enum_def);
                    } else {
                        break ImplTargetEnum::NotEnum;
                    }
                }
                Kind::SelfType => {
                    if !visited.insert(found.def) {
                        break ImplTargetEnum::Cycle;
                    }
                    if steps >= budget {
                        break ImplTargetEnum::Budget;
                    }
                    steps += 1;
                    let Some(impl_site) = target_def.site else {
                        break ImplTargetEnum::NotEnum;
                    };
                    let Some(crate::syntax::items::ItemKind::Impl { target, .. }) =
                        self.graph.item_kind_at(impl_site)
                    else {
                        break ImplTargetEnum::NotEnum;
                    };
                    current = Site {
                        file: impl_site.file,
                        node: *target,
                    };
                    scope = target_def.scope;
                }
                _ => break ImplTargetEnum::NotEnum,
            }
        };
        if !matches!(resolved, ImplTargetEnum::Budget) {
            self.impl_target_enums.insert(self_def, resolved);
        }
        Ok(resolved)
    }

    pub(super) fn fallback(def: DefId) -> Binding {
        Binding {
            def,
            access: Access::PUBLIC,
            origin: Origin::Direct,
            ambiguous: false,
        }
    }

    pub(super) fn check_access(
        &self,
        binding: Binding,
        module: ModuleId,
        namespace: Namespace,
        name: NameId,
    ) -> std::result::Result<Binding, Missing> {
        if binding.ambiguous {
            Err(Missing::Ambiguous(namespace, name))
        } else if !self.graph.allows(binding.access, module) {
            Err(Missing::Private(namespace, name))
        } else {
            Ok(binding)
        }
    }

    pub(super) fn lexical(
        &self,
        scope: ScopeId,
        name: NameId,
        namespace: Namespace,
        importing: bool,
        watch: impl FnMut(Key),
    ) -> std::result::Result<Option<Binding>, Missing> {
        self.lexical_in(scope, name, namespace, importing, 0, watch)
    }

    fn lexical_item(
        &self,
        query: Query,
        name: NameId,
        mut watch: impl FnMut(Key),
    ) -> std::result::Result<(Option<Binding>, ScopeId), Missing> {
        let (mut scope, mut context) = (query.scope, query.context);
        loop {
            let binding = self.lexical_in(
                scope,
                name,
                query.namespace,
                query.importing,
                context,
                &mut watch,
            )?;
            if binding.is_some() || context == 0 {
                return Ok((binding, scope));
            }
            let Some((definition, outer)) = self.graph.item_definition_scope(context) else {
                return Ok((None, scope));
            };
            scope = definition;
            context = outer;
        }
    }

    fn lexical_in(
        &self,
        mut scope: ScopeId,
        name: NameId,
        namespace: Namespace,
        importing: bool,
        context: u32,
        mut watch: impl FnMut(Key),
    ) -> std::result::Result<Option<Binding>, Missing> {
        let mut locals = true;
        let mut generics = true;
        let mut labels = true;
        let mut found: Option<Binding> = None;
        loop {
            let region = self.graph.scope(scope);
            let nominal_self = namespace == Namespace::Type && self.graph.names.get(name) == "Self";
            if nominal_self
                && generics
                && let Some(def) = region.nominal_self
            {
                return Ok(Some(Self::fallback(def)));
            }
            let key = Key {
                scope,
                name,
                namespace,
                context,
            };
            let mut candidate = None;
            if !region.flags.has(ScopeFlags::VARIANTS) || (generics && !importing) {
                watch(key);
                let parameter = if region.flags.has(ScopeFlags::VARIANTS)
                    || region.flags.has(ScopeFlags::ASSOCIATED)
                {
                    self.graph.displaced_parameter(key)
                } else {
                    None
                };
                candidate = parameter
                    .or_else(|| self.graph.binding(key))
                    .and_then(|binding| {
                        let def = self.graph.def(binding.def);
                        if (region.flags.has(ScopeFlags::ASSOCIATED)
                            || region.flags.has(ScopeFlags::VARIANTS))
                            && !matches!(def.kind, Kind::Generic | Kind::SelfType)
                        {
                            return None;
                        }
                        match def.kind {
                            Kind::Local | Kind::Parameter if !locals || importing => {
                                // An item boundary hides captured locals. An item
                                // in the same outer block is still in scope.
                                self.graph.shadowed_items.get(&key).copied()
                            }
                            Kind::Generic | Kind::SelfType if !generics || importing => None,
                            Kind::Label if !labels => None,
                            _ => Some(binding),
                        }
                    });
            }
            if let Some(binding) = candidate {
                if !importing {
                    return Ok(Some(binding));
                }
                if let Some(inner) = found {
                    if inner.def != binding.def {
                        return Err(Missing::Ambiguous(namespace, name));
                    }
                } else {
                    found = Some(binding);
                    if !matches!(binding.origin, Origin::Glob(_)) {
                        return Ok(found);
                    }
                }
            }
            if region.flags.has(ScopeFlags::BARRIER) {
                locals = false;
                labels = false;
                generics &= region.flags.has(ScopeFlags::INHERIT_GENERICS);
            }
            if region.flags.has(ScopeFlags::CLOSURE) {
                labels = false;
            }
            match region.parent {
                Some(parent) => scope = parent,
                None => return Ok(found),
            }
        }
    }
}

pub(super) fn path_part_offset(file: &load::File, node: NodeId, last: bool) -> Offset {
    let head = match file.arena.node(node).kind {
        Syntax::Path(_, parts) => {
            let mut parts = file.arena.children(parts);
            if last {
                parts.next_back()
            } else {
                parts.next()
            }
            .unwrap_or(node)
        }
        _ => node,
    };
    let head = match file.arena.node(head).kind {
        Syntax::Applied(base, ..) => base,
        _ => head,
    };
    file.span(head).start
}

pub(super) fn append_path(file: &load::File, node: NodeId, names: &mut Vec<NameId>) -> bool {
    let part_name = |node| {
        let base = match file.arena.node(node).kind {
            Syntax::Applied(base, ..) => base,
            _ => node,
        };
        file.name(base)
    };
    match file.arena.node(node).kind {
        Syntax::Path(absolute, parts) => {
            names.extend(file.arena.children(parts).map(part_name));
            absolute
        }
        Syntax::Name | Syntax::CrateRoot | Syntax::Applied(..) => {
            names.push(part_name(node));
            false
        }
        _ => unreachable!("expected path"),
    }
}
