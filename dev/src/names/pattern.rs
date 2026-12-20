use crate::fasthash::HashMap;

use crate::source::Span;
use crate::syntax::{Children, PatternFlavor};

use super::collect::{Phase, Resolver, Role, Work};
use super::resolve::{Found, Query};
use super::{
    Access, Definition, Error, FileId, Graph, Kind, NameId, Namespace, Result, ScopeId, Site,
    Syntax,
};

#[derive(Clone, Copy)]
pub(super) struct PatternBinding {
    site: Site,
    name: NameId,
    span: Span,
    mutable: bool,
    by_ref: bool,
}

#[derive(Default)]
pub(super) struct PatternBindings {
    order: Vec<PatternBinding>,
    modes: HashMap<(NameId, u32), (bool, bool)>,
}

impl Resolver {
    pub(super) fn parameters(
        &mut self,
        site: Site,
        scope: ScopeId,
        parameters: Children,
    ) -> Result {
        let file = site.file;
        let first = self.work.len();
        self.nodes(file, parameters, scope, Role::Type);
        if self.phase == Phase::Resolve {
            let mut scratch = std::mem::take(&mut self.pattern_scratch);
            let declaration = matches!(self.graph.syntax(site), Syntax::Item(id, _)
            if matches!(
                self.graph.modules.file(file).arena.items.records[id.0 as usize].kind,
                crate::syntax::items::ItemKind::Function { body: None, .. }
            ));
            let tracks_ordinals = self.tracks_parameter_ordinals();
            let prefix = self.pending_bindings.len() - self.skipped_parameter_bindings;
            for queued in (first..self.work.len()).rev() {
                let Work::Node(parameter, ..) = self.work[queued] else {
                    unreachable!()
                };
                let Some(site) = self.graph.unwrapped(parameter) else {
                    continue;
                };
                if let Syntax::Parameter(pattern, ty) = self.graph.syntax(site) {
                    // A declaration has no body in which two parameter
                    // names could collide. Keep their individual records
                    // while checking duplicates inside each pattern.
                    if declaration {
                        scratch.modes.clear();
                    }
                    if tracks_ordinals && ty.is_some() {
                        // Definitions synthesized by this input's type follow
                        // the bindings of the preceding inputs only.
                        let count = prefix + scratch.order.len();
                        self.work[queued] = Work::ParameterType(parameter, scope, count);
                    }
                    self.discover_pattern(
                        Site {
                            file,
                            node: pattern,
                        },
                        scope,
                        &mut scratch,
                    )?;
                }
            }
            self.save_pattern(scratch);
        } else {
            for node in self
                .graph
                .modules
                .file(file)
                .arena
                .children(parameters)
                .rev()
            {
                let Some(param) = self.graph.unwrapped(Site { file, node }) else {
                    continue;
                };
                if let Syntax::Parameter(pattern, _) = self.graph.syntax(param) {
                    self.work.push(Work::Pattern(
                        Site {
                            file,
                            node: pattern,
                        },
                        scope,
                        Kind::Parameter,
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn pattern(&mut self, site: Site, scope: ScopeId, kind: Kind) -> Result {
        let work_start = self.work.len();
        let mut scratch = std::mem::take(&mut self.pattern_scratch);
        self.discover_pattern(site, scope, &mut scratch)?;
        if self.work.len() == work_start {
            Self::bind_pattern(&mut self.graph, scope, kind, scratch.order.drain(..))?;
        } else if !scratch.order.is_empty() {
            self.work
                .insert(work_start, self.pattern_install(scope, kind));
        }
        self.save_pattern(scratch);
        Ok(())
    }

    // Keep bindings off the lexical map until deferred pattern operands and,
    // for parameters, the rest of the signature have been resolved.
    pub(super) fn schedule_pattern_install(&mut self, scope: ScopeId, kind: Kind) {
        if self.phase == Phase::Resolve {
            self.work.push(self.pattern_install(scope, kind));
        }
    }

    fn pattern_install(&self, scope: ScopeId, kind: Kind) -> Work {
        Work::InstallPattern(scope, kind, self.pending_bindings.len())
    }

    fn save_pattern(&mut self, mut scratch: PatternBindings) {
        self.pending_bindings.append(&mut scratch.order);
        scratch.modes.clear();
        self.pattern_scratch = scratch;
    }

    pub(super) fn install_pattern(&mut self, scope: ScopeId, kind: Kind, start: usize) -> Result {
        Self::bind_pattern(
            &mut self.graph,
            scope,
            kind,
            self.pending_bindings.drain(start..),
        )
    }

    fn bind_pattern(
        graph: &mut Graph,
        scope: ScopeId,
        kind: Kind,
        bindings: impl Iterator<Item = PatternBinding>,
    ) -> Result {
        let access = Access::local(graph.scope(scope).module);
        for binding in bindings {
            let definition = Definition {
                name: binding.name,
                scope,
                access,
                site: Some(binding.site),
                members: None,
                namespace: Namespace::Value,
                kind,
            };
            graph.define(definition, binding.span.start, true, true)?;
        }
        Ok(())
    }

    fn discover_pattern(
        &mut self,
        site: Site,
        scope: ScopeId,
        bindings: &mut PatternBindings,
    ) -> Result {
        let Some(site) = self.graph.unwrapped(site) else {
            return Ok(());
        };
        let resolving = self.phase == Phase::Resolve;
        let file = site.file;
        match self.graph.syntax(site) {
            Syntax::Binding {
                mutable,
                by_ref,
                name: span,
                subpattern,
            } => {
                if resolving {
                    let name = self.graph.modules.file(file).name(site.node);
                    let module = self.graph.scope(scope).module;
                    let item = match self.lexical(scope, name, Namespace::Value, false, |_| {}) {
                        Ok(None) => {
                            self.expanded_prelude_head(module, name, Namespace::Value, |_| {})
                        }
                        Ok(binding) => binding,
                        Err(_) => None,
                    }
                    .filter(|binding| {
                        matches!(
                            self.graph.def(binding.def).kind,
                            Kind::Const
                                | Kind::Constructor
                                | Kind::Variant
                                | Kind::Static
                                | Kind::Generic
                        )
                    });
                    if let Some(binding) = item {
                        let binding = self
                            .check_access(binding, module, Namespace::Value, name)
                            .map_err(|error| self.lookup_error(site, error))?;
                        let kind = self.graph.def(binding.def).kind;
                        if mutable || by_ref || subpattern.is_some() || kind == Kind::Static {
                            return Err(self.graph.error(
                                site,
                                "pattern binding cannot shadow a constant, static or constructor",
                            ));
                        }
                        if kind == Kind::Generic {
                            return Err(self
                                .graph
                                .error(site, "const parameters cannot be used in patterns"));
                        }
                        self.reference(site, scope, Namespace::Value, Found::Binding(binding));
                    } else {
                        self.remember_binding(
                            bindings,
                            PatternBinding {
                                site,
                                name,
                                span,
                                mutable,
                                by_ref,
                            },
                        )?;
                    }
                }
                if let Some(subpattern) = subpattern {
                    self.discover_pattern(
                        Site {
                            file,
                            node: subpattern,
                        },
                        scope,
                        bindings,
                    )?;
                }
            }
            Syntax::Receiver(mutable, lifetime) => {
                if resolving {
                    let name = self.graph.modules.file(file).name(site.node);
                    if !matches!(self.graph.names.get(name), "static" | "_") {
                        let query = Query {
                            scope,
                            namespace: Namespace::Lifetime,
                            context: self.graph.item_context_at(
                                file,
                                self.graph.modules.file(file).span(site.node).start,
                            ),
                            absolute: false,
                            importing: false,
                            library_prefixes: false,
                        };
                        let found = self
                            .lookup_path(query, &[name], |_| {})
                            .map_err(|_| self.graph.error(site, "unresolved lifetime name"))?;
                        self.reference(site, scope, Namespace::Lifetime, found);
                    }
                    let name = self.graph.names.intern("self");
                    self.remember_binding(
                        bindings,
                        PatternBinding {
                            site,
                            name,
                            span: lifetime,
                            mutable,
                            by_ref: false,
                        },
                    )?;
                }
            }
            Syntax::Pattern(PatternFlavor::Or, _, alternatives) if resolving => {
                let mut first = PatternBindings::default();
                let mut branch = PatternBindings::default();
                let len = self
                    .graph
                    .modules
                    .file(file)
                    .arena
                    .children(alternatives)
                    .len();
                for index in 0..len {
                    let node = self
                        .graph
                        .modules
                        .file(file)
                        .arena
                        .child_at(alternatives, index)
                        .ok_or(crate::source::Missing("syntax child"))?;
                    let alternative = Site { file, node };
                    if index == 0 {
                        self.discover_pattern(alternative, scope, &mut first)?;
                    } else {
                        branch.order.clear();
                        branch.modes.clear();
                        self.discover_pattern(alternative, scope, &mut branch)?;
                        if first.modes != branch.modes {
                            return Err(self.graph.error(
                                alternative,
                                "or-pattern alternatives bind different names or modes",
                            ));
                        }
                    }
                }
                for binding in first.order {
                    self.remember_binding(bindings, binding)?;
                }
            }
            Syntax::Pattern(_, path, children) => {
                if let Some(node) = path {
                    self.pattern_path(Site { file, node }, scope, Role::Value)?;
                }
                self.pattern_children(file, children, scope, bindings)?;
            }
            Syntax::StructPattern(path, fields, _) => {
                self.pattern_path(Site { file, node: path }, scope, Role::Type)?;
                self.pattern_children(file, fields, scope, bindings)?;
            }
            Syntax::ReferencePattern(_, child)
            | Syntax::PatternField(_, child)
            | Syntax::Group(child) => {
                self.discover_pattern(Site { file, node: child }, scope, bindings)?;
            }
            Syntax::Name | Syntax::CrateRoot | Syntax::Path(..) | Syntax::Applied(..) => {
                self.pattern_path(site, scope, Role::Value)?;
            }
            Syntax::Macro(..) | Syntax::Qualified(..) | Syntax::PatternRange(..) => {
                self.work.push(Work::Node(site, scope, Role::Value));
            }
            Syntax::Literal(_) | Syntax::RestPattern | Syntax::Wildcard | Syntax::Unary(..) => {}
            _ => unreachable!("expected pattern"),
        }
        Ok(())
    }

    fn pattern_children(
        &mut self,
        file: FileId,
        list: Children,
        scope: ScopeId,
        bindings: &mut PatternBindings,
    ) -> Result {
        let len = self.graph.modules.file(file).arena.children(list).len();
        for index in 0..len {
            let node = self
                .graph
                .modules
                .file(file)
                .arena
                .child_at(list, index)
                .ok_or(crate::source::Missing("syntax child"))?;
            self.discover_pattern(Site { file, node }, scope, bindings)?;
        }
        Ok(())
    }

    fn pattern_path(&mut self, site: Site, scope: ScopeId, role: Role) -> Result {
        if matches!(self.graph.syntax(site), Syntax::Qualified(..)) {
            // A bare <Enum>::Variant is a value pattern. A tuple or
            // record suffix uses the separate qualified-pattern feature.
            if let Some(expansion) = &self.graph.expansion
                && !self.graph.requests_feature("more_qualified_paths")
                && !expansion.permits_feature(
                    site.file,
                    self.graph.modules.file(site.file).span(site.node).start,
                    "more_qualified_paths",
                )
            {
                return Err(self.graph.error(
                    site,
                    "qualified constructor patterns require more_qualified_paths",
                ));
            }
            self.work.push(Work::Node(site, scope, role));
            return Ok(());
        }
        if self.phase == Phase::Resolve {
            self.reference_path(site, scope, role)?;
        }
        self.path_arguments(site, scope);
        Ok(())
    }

    fn remember_binding(&self, bindings: &mut PatternBindings, binding: PatternBinding) -> Result {
        let context = self
            .graph
            .syntax_context(binding.site.file, binding.span.start);
        if bindings
            .modes
            .insert((binding.name, context), (binding.mutable, binding.by_ref))
            .is_some()
        {
            return Err(Error::new(
                binding.site.file,
                binding.span.start,
                "duplicate binding in pattern or parameters",
            ));
        }
        bindings.order.push(binding);
        Ok(())
    }
}
