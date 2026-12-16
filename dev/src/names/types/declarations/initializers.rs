use super::{
    Annotation, Checker, DefId, Initializer, InitializerKind, ItemKind, List, Missing, NodeId,
    Result, Shape, Site, Syntax, Term, Terms, TypeFlavor, UNIT, UnaryOp, constants,
};

impl Checker<'_> {
    pub(super) fn reserve_initializers(
        &mut self,
        impl_member: impl Fn(crate::names::ScopeId) -> bool,
    ) {
        self.status.reserved_initializers = true;
        for (index, &def) in self.graph.definitions.locals() {
            use crate::names::Kind;
            if !matches!(def.kind, Kind::Const | Kind::Static) || impl_member(def.scope) {
                continue;
            }
            let Some(source) = def.site else { continue };
            if let Some((_, Some(value), kind)) = self.initializer_syntax(source) {
                self.typed.initializers.push(Initializer {
                    def: DefId::new(index),
                    source,
                    ty: UNIT,
                    value: source.child(value),
                    kind,
                    facts: 0,
                });
            }
        }
    }

    pub(super) fn initializer_syntax(
        &self,
        source: Site,
    ) -> Option<(NodeId, Option<NodeId>, InitializerKind)> {
        let Syntax::Item(_, _) = self.syntax(source) else {
            return None;
        };
        let (annotation, value, kind) = match self.item(source).kind {
            ItemKind::Const(ty, value) => (ty, value, InitializerKind::Const),
            ItemKind::Static {
                ty, value, mutable, ..
            } => (
                ty,
                value,
                if mutable {
                    InitializerKind::StaticMut
                } else {
                    InitializerKind::Static
                },
            ),
            _ => return None,
        };
        Some((annotation, value, kind))
    }

    pub(in crate::names::types) fn require_initializer_type(
        &mut self,
        def: DefId,
        site: Site,
    ) -> Result<()> {
        if self.typed.definitions[def.index()].is_some() || !self.status.reserved_initializers {
            return Ok(());
        }
        if let Ok(index) = self
            .typed
            .initializers
            .binary_search_by_key(&def, |init| init.def)
        {
            let init = self.typed.initializers[index];
            let (annotation, value, kind) = self
                .initializer_syntax(init.source)
                .ok_or(Missing("initializer syntax"))?;
            self.start_const_query(site, init.source, constants::QueryKind::Ordinary)?;
            if self.pending_fields.is_some() {
                self.require_initializer_operand(init.source.child(annotation), init.value)?;
            }
            self.initializer(
                def,
                init.source,
                annotation,
                value,
                kind,
                (&mut Terms::default(), &mut Vec::new()),
            )?;
            self.finish_const_query(init.source);
        }
        Ok(())
    }

    fn require_initializer_operand(&mut self, ty: Site, value: Site) -> Result<()> {
        let (Some(ty), Some(value)) = (self.graph.unwrapped(ty), self.graph.unwrapped(value))
        else {
            return Ok(());
        };
        if matches!(self.syntax(ty), Syntax::FunctionType(_))
            && let Some(&def) = self.references.get(&value)
            && self.graph.def(def).kind == crate::names::Kind::Function
        {
            // The direct function item supplies an independent signature
            // for the initializer's coercion to the written pointer type.
            return self.require_const_function(def, value);
        }
        let (Syntax::Type(TypeFlavor::Ref, children), Syntax::Unary(UnaryOp::Borrow, borrowed)) =
            (self.syntax(ty), self.syntax(value))
        else {
            return Ok(());
        };
        let referent = self
            .children(ty, children)
            .next_back()
            .ok_or(Missing("syntax child"))?;
        let borrowed = value.child(borrowed);
        let Some(borrowed) = self.graph.unwrapped(borrowed) else {
            return Ok(());
        };
        let Syntax::Call(callee, _) = self.syntax(borrowed) else {
            return Ok(());
        };
        let callee = borrowed.child(callee);
        let Some(&constructor) = self.references.get(&callee) else {
            return Ok(());
        };
        if self.typed.definitions[constructor.index()].is_none()
            && let Some(&(result, _)) = self.typed.aggregates.constructors.get(&constructor)
            && let Shape::Aggregate(owner, _, List::EMPTY, List::EMPTY) =
                self.typed.types.get(result)
            && self.resolved_type(referent) == Some(owner)
        {
            // An early initializer borrows this closed constructor's result.
            // Complete the known declaration before forming the reference.
            self.require_const_constructor(constructor, callee, None)?;
        }
        Ok(())
    }

    pub(super) fn initializer(
        &mut self,
        def: DefId,
        source: Site,
        ty: NodeId,
        value: Option<NodeId>,
        kind: InitializerKind,
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
    ) -> Result<()> {
        let foreign = self
            .library
            .and_then(|library| library.static_imports.get(&def))
            .copied();
        if value.is_none() && foreign.is_none() {
            return Err(self.error(source, "item requires a definition"));
        }
        let reserved_index = if self.status.reserved_initializers && value.is_some() {
            let index = self
                .typed
                .initializers
                .binary_search_by_key(&def, |init| init.def)
                .map_err(|_| self.error(source, "associated constants require typed selection"))?;
            Some(index)
        } else {
            None
        };
        let mut annotation = Annotation::new(self, terms, facts, None, None);
        annotation.elision.static_lifetime = true;
        let ty = annotation.lower(source.child(ty), 0)?.resolved_type()?;
        self.publish_type_facts(facts)?;
        let defer_storage = self.for_lowir
            && !self.status.aggregate_properties_ready
            && self.typed.types.has_generic_aggregates();
        if (!self.typed.types.well_formed(ty) || !self.typed.types.sized(ty)) && !defer_storage {
            return Err(self.error(
                source,
                "constant and static types must be well-formed and sized",
            ));
        }
        self.typed.definitions[def.index()] = Some(ty);
        if let Some(import) = foreign {
            self.typed.imported_statics.insert(
                def,
                constants::ImportedStatic {
                    ty,
                    mutable: matches!(kind, InitializerKind::StaticMut),
                    unsafe_: import.unsafe_,
                    weak: import.weak,
                    value: constants::ImportedStaticValue::Foreign,
                },
            );
            return Ok(());
        }
        let scope = self.graph.def(def).scope;
        if self.graph.modules.get(self.graph.scope(scope).module).scope == Some(scope) {
            self.record(source, ty, None);
        }
        self.save_initializer(
            reserved_index,
            Initializer {
                def,
                source,
                ty,
                value: source.child(value.ok_or(Missing("evaluated value"))?),
                kind,
                facts: 0,
            },
        );
        Ok(())
    }

    pub(super) fn save_initializer(
        &mut self,
        reserved_index: Option<usize>,
        initializer: Initializer,
    ) {
        if let Some(index) = reserved_index {
            self.typed.initializers[index] = initializer;
        } else {
            self.typed.initializers.push(initializer);
        }
    }
}
