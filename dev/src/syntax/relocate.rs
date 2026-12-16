use crate::source::{Missing, output_index};
use std::ops::Range;

use super::items::{
    FieldName, FunctionQualifiers, ItemId, ItemKind, Modifier, ModifierId, Visibility,
};
use super::{
    Arena, AttributeCapture, Children, NodeId, NonZeroU32, RangeEnd, Relocation, Syntax, items,
};

pub(crate) struct Installed {
    old_start: usize,
    new_start: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct InstalledTables {
    pub(crate) trees: u32,
    pub(crate) attributes: u32,
    captures: u32,
}

impl Installed {
    pub(crate) fn node(&self, node: NodeId) -> NodeId {
        NodeId::new(self.new_start + (node.index() - self.old_start))
    }
}

impl Arena {
    pub(crate) fn install(
        &mut self,
        original: &Arena,
        nodes: Range<usize>,
        spans: Relocation,
    ) -> Result<Installed, Missing> {
        self.install_nodes(original, nodes, spans, None)
    }

    pub(crate) fn install_all(
        &mut self,
        original: &Arena,
        spans: Relocation,
    ) -> Result<(Installed, InstalledTables), Missing> {
        let bases = InstalledTables {
            trees: output_index(self.forest.nodes.len())?,
            attributes: output_index(self.attributes.len())?,
            captures: output_index(self.captures.len())?,
        };
        self.forest.install(
            &original.forest,
            0..output_index(original.forest.nodes.len())?,
            spans,
        )?;
        self.captures.extend(
            original
                .captures
                .iter()
                .map(|range| range.start + bases.trees..range.end + bases.trees),
        );
        self.attributes
            .extend(original.attributes.iter().map(|attr| AttributeCapture {
                span: spans.span(attr.span),
                style: attr.style,
                bracket: attr.bracket.map(|id| id + bases.trees),
            }));
        Ok((
            self.install_nodes(original, 0..original.len(), spans, Some(bases))?,
            bases,
        ))
    }

    fn install_nodes(
        &mut self,
        original: &Arena,
        nodes: Range<usize>,
        spans: Relocation,
        tables: Option<InstalledTables>,
    ) -> Result<Installed, Missing> {
        let installed = Installed {
            old_start: nodes.start,
            new_start: self.len(),
        };
        self.has_super_let |= original.has_super_let;
        let mut copy = CopySyntax {
            original,
            arena: self,
            ids: &installed,
            spans,
            tables,
        };
        copy.arena.nodes.reserve(nodes.len());
        for node in &original.nodes[nodes] {
            let kind = copy.syntax(node.kind)?;
            copy.arena.push(spans.span(node.span), kind);
        }
        Ok(installed)
    }
}

struct CopySyntax<'a> {
    original: &'a Arena,
    arena: &'a mut Arena,
    ids: &'a Installed,
    spans: Relocation,
    tables: Option<InstalledTables>,
}

impl CopySyntax<'_> {
    fn list(&mut self, children: Children) -> Result<Children, Missing> {
        let relocate_node = |id| self.ids.node(id);
        let Some(key) = children.0 else {
            return Ok(children);
        };
        let entries = &self.original.children[key.get() as usize - 1..];
        let count = entries[0].get() as usize;
        let start = self.arena.children.len();
        let key = NonZeroU32::new(output_index(start + 1)?);
        self.arena.children.push(entries[0]);
        self.arena.children.extend(
            entries[1..=count]
                .iter()
                .map(|&child| relocate_node(NodeId(child)).0),
        );
        Ok(Children(key))
    }

    fn visibility(&self, visibility: Visibility) -> Visibility {
        match visibility {
            Visibility::Restricted(path) => Visibility::Restricted(self.ids.node(path)),
            other => other,
        }
    }

    fn capture(&mut self, id: u32) -> Result<u32, Missing> {
        if let Some(tables) = self.tables {
            return tables
                .captures
                .checked_add(id)
                .ok_or(Missing("relocated capture"));
        }
        let range = self.original.captures[id as usize].clone();
        let range = self
            .arena
            .forest
            .install(&self.original.forest, range, self.spans)?;
        let index = output_index(self.arena.captures.len())?;
        self.arena.captures.push(range);
        Ok(index)
    }

    fn attributes(&mut self, start: u32, end: u32) -> Result<Range<u32>, Missing> {
        if let Some(tables) = self.tables {
            let offset = |index: u32| {
                index
                    .checked_add(tables.attributes)
                    .ok_or(Missing("relocated attribute range"))
            };
            return Ok(offset(start)?..offset(end)?);
        }
        let next = output_index(self.arena.attributes.len())?;
        for attr in &self.original.attributes[start as usize..end as usize] {
            let bracket = if let Some(id) = attr.bracket {
                let end = self.original.forest.nodes[id as usize].after(id);
                Some(
                    self.arena
                        .forest
                        .install(&self.original.forest, id..end, self.spans)?
                        .start,
                )
            } else {
                None
            };
            self.arena.attributes.push(AttributeCapture {
                span: self.spans.span(attr.span),
                style: attr.style,
                bracket,
            });
        }
        Ok(next..next
            .checked_add(end - start)
            .ok_or(Missing("attribute range"))?)
    }

    fn syntax(&mut self, kind: Syntax) -> Result<Syntax, Missing> {
        use Syntax::{
            Applied, Arm, Array, AssemblyArguments, AssemblyAssignment, AssemblyOperand,
            AssemblyOutputs, AssemblyPointer, AssemblyRegisterValue, AssemblyValueOperand,
            AssemblyWord, Attributed, Binary, Binding, Block, Bound, Break, Call, Cast, Closure,
            ConstClosure, Constraint, Continue, CpuId, Crate, CrateRoot, DeferredLiteral,
            DivideWide, EmptyStatement, Expansion, Field, FieldDefinition, FieldInit,
            FieldRepresentation, FloatAssembly, For, FunctionType, Generic, GenericMethodCall,
            GlobalAssembly, Group, If, Index, InferType, InlineAssembly, Item, Label, LayoutOffset,
            Let, LetCondition, Literal, Loop, Macro, MaskedAssembly, Match, MemoryAssembly,
            MethodCall, MethodName, NakedAssembly, Name, NeverType, Parameter, Path, Pattern,
            PatternField, PatternRange, PreciseCapture, Qualified, Range, Receiver,
            ReferencePattern, Repeat, RestPattern, RestrictedFieldDefinition, Return,
            ScalarAssembly, Statement, StreamingLoad, StreamingStore, Struct, StructPattern,
            TraitType, TryBlock, Tuple, Type, Unary, UseTree, Variadic, Variant, Where, While,
            Wildcard, Yield,
        };
        let ids = self.ids;
        let spans = self.spans;
        let relocate_node = |id| ids.node(id);
        let opt = |id: Option<NodeId>| id.map(relocate_node);
        let relocate_span = |span| spans.span(span);
        let field =
            |name: Option<FieldName>| name.map(|field| FieldName::new(relocate_span(field.span())));
        Ok(match kind {
            Name | CrateRoot | EmptyStatement | Wildcard | RestPattern | InferType | NeverType
            | Variadic => kind,
            Literal(id) => Literal(self.arena.literals.install(
                &self.original.literals,
                id,
                spans,
            )?),
            DeferredLiteral(kind, offset) => DeferredLiteral(kind, spans.offset(offset)),
            MethodName(name) => MethodName(relocate_span(name)),
            Path(abs, list) => Path(abs, self.list(list)?),
            Group(child) => Group(relocate_node(child)),
            Tuple(list) => Tuple(self.list(list)?),
            Array(list) => Array(self.list(list)?),
            Repeat(a, b) => Repeat(relocate_node(a), relocate_node(b)),
            Unary(op, child) => Unary(op, relocate_node(child)),
            Binary(mut op, a, b) => {
                op.start = spans.offset(op.start);
                Binary(op, relocate_node(a), relocate_node(b))
            }
            Range(inc, a, b) => Range(inc, opt(a), opt(b)),
            Cast(a, b) => Cast(relocate_node(a), relocate_node(b)),
            Call(fun, args) => Call(relocate_node(fun), self.list(args)?),
            MethodCall(receiver, name, args) => MethodCall(
                relocate_node(receiver),
                relocate_span(name),
                self.list(args)?,
            ),
            Index(a, b) => Index(relocate_node(a), relocate_node(b)),
            Field(child, name) => Field(relocate_node(child), relocate_span(name)),
            Struct(path, fields, base) => {
                Struct(relocate_node(path), self.list(fields)?, opt(base))
            }
            FieldInit(name, child) => FieldInit(relocate_span(name), relocate_node(child)),
            Block(flavor, body, tail) => Block(flavor, self.list(body)?, opt(tail)),
            TryBlock(child) => TryBlock(relocate_node(child)),
            Statement(child, semicolon) => Statement(relocate_node(child), semicolon),
            Let {
                super_let,
                pattern,
                ty,
                value,
                otherwise,
            } => Let {
                super_let,
                pattern: relocate_node(pattern),
                ty: opt(ty),
                value: opt(value),
                otherwise: opt(otherwise),
            },
            LetCondition(a, b) => LetCondition(relocate_node(a), relocate_node(b)),
            If(a, b, c) => If(relocate_node(a), relocate_node(b), opt(c)),
            Loop(child) => Loop(relocate_node(child)),
            While(a, b) => While(relocate_node(a), relocate_node(b)),
            For(a, b, c) => For(relocate_node(a), relocate_node(b), relocate_node(c)),
            Label(name, body) => Label(relocate_span(name), relocate_node(body)),
            Return(value) => Return(opt(value)),
            Yield(value) => Yield(opt(value)),
            Break(label, value) => Break(label.map(relocate_span), opt(value)),
            Continue(label) => Continue(label.map(relocate_span)),
            Match(child, arms) => Match(relocate_node(child), self.list(arms)?),
            Arm(pattern, cond, body) => Arm(relocate_node(pattern), opt(cond), relocate_node(body)),
            Closure {
                moving,
                asynchronous,
                static_,
                parameters,
                result,
                body,
            } => Closure {
                moving,
                asynchronous,
                static_,
                parameters: self.list(parameters)?,
                result: opt(result),
                body: relocate_node(body),
            },
            ConstClosure(child) => ConstClosure(relocate_node(child)),
            Parameter(pattern, ty) => Parameter(relocate_node(pattern), opt(ty)),
            Macro(path, capture) => Macro(relocate_node(path), self.capture(capture)?),
            Expansion(list, tail) => Expansion(self.list(list)?, opt(tail)),
            AssemblyArguments(templates, operands, options, abis) => {
                AssemblyArguments(self.list(templates)?, self.list(operands)?, options, abis)
            }
            AssemblyValueOperand(value, name, class) => {
                AssemblyValueOperand(relocate_node(value), relocate_span(name), class)
            }
            AssemblyOperand(input, output, name, class, late) => {
                AssemblyOperand(opt(input), opt(output), relocate_span(name), class, late)
            }
            AssemblyAssignment(place, result) => {
                AssemblyAssignment(relocate_node(place), relocate_node(result))
            }
            AssemblyOutputs(packet, outputs) => {
                AssemblyOutputs(relocate_node(packet), self.list(outputs)?)
            }
            InlineAssembly(template, inputs) => InlineAssembly(template, self.list(inputs)?),
            AssemblyWord(index, wide) => AssemblyWord(index, wide),
            AssemblyRegisterValue(index) => AssemblyRegisterValue(index),
            AssemblyPointer(index) => AssemblyPointer(index),
            NakedAssembly(template, inputs) => NakedAssembly(template, self.list(inputs)?),
            GlobalAssembly(template, inputs) => GlobalAssembly(template, self.list(inputs)?),
            MemoryAssembly(op, inputs, order) => MemoryAssembly(op, self.list(inputs)?, order),
            CpuId(inputs, reverse) => CpuId(inputs.map(relocate_node), reverse),
            DivideWide(inputs, order) => DivideWide(inputs.map(relocate_node), order),
            FloatAssembly(op, inputs, order) => FloatAssembly(op, inputs.map(opt), order),
            MaskedAssembly(op, inputs, order) => MaskedAssembly(op, inputs.map(opt), order),
            StreamingStore(op, inputs, address_first) => {
                StreamingStore(op, inputs.map(relocate_node), address_first)
            }
            StreamingLoad(op, input) => StreamingLoad(op, relocate_node(input)),
            ScalarAssembly(op, inputs, invert) => ScalarAssembly(op, inputs.map(opt), invert),
            Binding {
                mutable,
                by_ref,
                name,
                subpattern,
            } => Binding {
                mutable,
                by_ref,
                name: relocate_span(name),
                subpattern: opt(subpattern),
            },
            Pattern(flavor, path, list) => Pattern(flavor, opt(path), self.list(list)?),
            ReferencePattern(mutable, pattern) => ReferencePattern(mutable, relocate_node(pattern)),
            Type(flavor, list) => Type(flavor, self.list(list)?),
            Crate(list) => Crate(self.list(list)?),
            Item(id, modifier) => {
                let id = self.item(id)?;
                let modifier = modifier
                    .map(|modifier| self.modifier(modifier))
                    .transpose()?;
                Item(id, modifier)
            }
            Attributed(start, end, child) => {
                let range = self.attributes(start, end)?;
                Attributed(range.start, range.end, relocate_node(child))
            }
            Applied(base, args, result, parenthesized) => Applied(
                relocate_node(base),
                self.list(args)?,
                opt(result),
                parenthesized,
            ),
            Qualified(a, b, c) => Qualified(relocate_node(a), opt(b), relocate_node(c)),
            Constraint(name, equals, bounds) => {
                Constraint(relocate_node(name), opt(equals), self.list(bounds)?)
            }
            Bound(relaxed, binders, ty, constant) => Bound(
                relaxed,
                binders.map(|list| self.list(list)).transpose()?,
                relocate_node(ty),
                constant,
            ),
            Generic(id) => Generic(self.generic(id)?),
            Where(binders, ty, bounds) => Where(
                binders.map(|list| self.list(list)).transpose()?,
                relocate_node(ty),
                self.list(bounds)?,
            ),
            FunctionType(id) => FunctionType(self.function_type(id)?),
            TraitType(opaque, bounds) => TraitType(opaque, self.list(bounds)?),
            PreciseCapture(list) => PreciseCapture(self.list(list)?),
            FieldDefinition(name, vis, ty) => FieldDefinition(field(name), vis, relocate_node(ty)),
            RestrictedFieldDefinition(name, vis, ty) => {
                RestrictedFieldDefinition(field(name), relocate_node(vis), relocate_node(ty))
            }
            Variant(id) => Variant(self.variant(id)?),
            UseTree(id) => UseTree(self.use_tree(id)?),
            StructPattern(path, fields, rest) => {
                StructPattern(relocate_node(path), self.list(fields)?, rest)
            }
            PatternField(name, pattern) => {
                PatternField(relocate_span(name), relocate_node(pattern))
            }
            PatternRange(a, b, end) => PatternRange(
                opt(a),
                opt(b),
                match end {
                    RangeEnd::Ellipsis(at) => RangeEnd::Ellipsis(spans.offset(at)),
                    _ => end,
                },
            ),
            Receiver(mutable, name) => Receiver(mutable, relocate_span(name)),
            GenericMethodCall(receiver, method, args) => GenericMethodCall(
                relocate_node(receiver),
                relocate_node(method),
                self.list(args)?,
            ),
            LayoutOffset(owner, path) => LayoutOffset(relocate_node(owner), relocate_node(path)),
            FieldRepresentation(owner, path) => {
                FieldRepresentation(relocate_node(owner), relocate_node(path))
            }
        })
    }

    fn item(&mut self, id: ItemId) -> Result<ItemId, Missing> {
        use ItemKind::{
            Const, Enum, ExternBlock, ExternCrate, ForeignType, Function, Impl, MacroDeclaration,
            MacroInvocation, MacroRules, Module, Static, Struct, Trait, TraitAlias, TypeAlias,
            Union, Use,
        };
        let item = &self.original.items.records[id.0 as usize];
        let ids = self.ids;
        let relocate_node = |id| ids.node(id);
        let opt = |id: Option<NodeId>| id.map(relocate_node);
        let kind = match &item.kind {
            Function {
                qualifiers,
                parameters,
                result,
                body,
            } => Function {
                qualifiers: FunctionQualifiers {
                    associated: qualifiers.associated,
                    abi: opt(qualifiers.abi),
                    constant: qualifiers.constant,
                    asynchronous: qualifiers.asynchronous,
                    unsafe_: qualifiers.unsafe_,
                    safe: qualifiers.safe,
                    external: qualifiers.external,
                },
                parameters: self.list(*parameters)?,
                result: opt(*result),
                body: opt(*body),
            },
            Struct(shape, list) => Struct(*shape, self.list(*list)?),
            Enum(list) => Enum(self.list(*list)?),
            Union(list) => Union(self.list(*list)?),
            Trait {
                constant,
                unsafe_,
                auto,
                bounds,
                items,
            } => Trait {
                constant: *constant,
                unsafe_: *unsafe_,
                auto: *auto,
                bounds: self.list(*bounds)?,
                items: self.list(*items)?,
            },
            TraitAlias(bounds) => TraitAlias(self.list(*bounds)?),
            Impl {
                constant,
                unsafe_,
                negative,
                trait_path,
                target,
                items,
            } => Impl {
                constant: *constant,
                unsafe_: *unsafe_,
                negative: *negative,
                trait_path: opt(*trait_path),
                target: relocate_node(*target),
                items: self.list(*items)?,
            },
            Const(ty, value) => Const(relocate_node(*ty), opt(*value)),
            Static {
                mutable,
                unsafe_,
                safe,
                ty,
                value,
            } => Static {
                mutable: *mutable,
                unsafe_: *unsafe_,
                safe: *safe,
                ty: relocate_node(*ty),
                value: opt(*value),
            },
            TypeAlias(bounds, ty) => TypeAlias(self.list(*bounds)?, opt(*ty)),
            ForeignType(span) => ForeignType(self.spans.span(*span)),
            Module(unsafe_, items) => {
                Module(*unsafe_, items.map(|list| self.list(list)).transpose()?)
            }
            Use(node) => Use(relocate_node(*node)),
            ExternCrate(alias) => ExternCrate(alias.map(|span| self.spans.span(span))),
            ExternBlock(unsafe_, abi, items) => {
                ExternBlock(*unsafe_, opt(*abi), self.list(*items)?)
            }
            MacroRules(capture) => MacroRules(self.capture(*capture)?),
            MacroDeclaration(matcher, body) => {
                let matcher = if let Some(matcher) = matcher {
                    let id = self
                        .capture(matcher.get() - 1)?
                        .checked_add(1)
                        .ok_or(Missing("relocated matcher"))?;
                    NonZeroU32::new(id)
                } else {
                    None
                };
                MacroDeclaration(matcher, self.capture(*body)?)
            }
            MacroInvocation(call) => MacroInvocation(relocate_node(*call)),
        };
        let copy = items::Item {
            name: item.name.map(|name| self.spans.span(name)),
            visibility: self.visibility(item.visibility),
            generics: self.list(item.generics)?,
            where_clause: self.list(item.where_clause)?,
            kind,
        };
        let index = output_index(self.arena.items.records.len())?;
        self.arena.items.records.push(copy);
        Ok(ItemId(index))
    }

    fn modifier(&mut self, id: ModifierId) -> Result<ModifierId, Missing> {
        let modifier = match self.original.items.modifiers[id.0.get() as usize - 1] {
            Modifier::Final(span) => Modifier::Final(self.spans.span(span)),
            Modifier::Default(span) => Modifier::Default(self.spans.span(span)),
            Modifier::ImplRestriction(path) => Modifier::ImplRestriction(self.ids.node(path)),
        };
        self.arena.items.modifiers.push(modifier);
        let id = output_index(self.arena.items.modifiers.len())?;
        Ok(ModifierId(
            NonZeroU32::new(id).ok_or(Missing("installed modifier"))?,
        ))
    }

    fn generic(&mut self, id: u32) -> Result<u32, Missing> {
        let generic = &self.original.items.generics[id as usize];
        let bounds = self.list(generic.bounds)?;
        let copy = items::Generic {
            kind: generic.kind,
            name: self.spans.span(generic.name),
            bounds,
            ty: generic.ty.map(|node| self.ids.node(node)),
            default: generic.default.map(|node| self.ids.node(node)),
        };
        let index = output_index(self.arena.items.generics.len())?;
        self.arena.items.generics.push(copy);
        Ok(index)
    }

    fn function_type(&mut self, id: u32) -> Result<u32, Missing> {
        let fun = &self.original.items.function_types[id as usize];
        let binders = fun.binders.map(|list| self.list(list)).transpose()?;
        let parameters = self.list(fun.parameters)?;
        let copy = items::FunctionType {
            unsafe_: fun.unsafe_,
            external: fun.external,
            abi: fun.abi.map(|node| self.ids.node(node)),
            result: fun.result.map(|node| self.ids.node(node)),
            binders,
            parameters,
        };
        let index = output_index(self.arena.items.function_types.len())?;
        self.arena.items.function_types.push(copy);
        Ok(index)
    }

    fn variant(&mut self, id: u32) -> Result<u32, Missing> {
        let variant = &self.original.items.variants[id as usize];
        let fields = self.list(variant.fields)?;
        let copy = items::Variant {
            name: self.spans.span(variant.name),
            shape: variant.shape,
            fields,
            discriminant: variant.discriminant.map(|node| self.ids.node(node)),
        };
        let index = output_index(self.arena.items.variants.len())?;
        self.arena.items.variants.push(copy);
        Ok(index)
    }

    fn use_tree(&mut self, id: u32) -> Result<u32, Missing> {
        let tree = &self.original.items.use_trees[id as usize];
        let children = self.list(tree.children)?;
        let copy = items::UseTree {
            prefix: tree.prefix.map(|node| self.ids.node(node)),
            alias: tree.alias.map(|node| self.ids.node(node)),
            children,
            glob: tree.glob,
            group: tree.group,
        };
        let index = output_index(self.arena.items.use_trees.len())?;
        self.arena.items.use_trees.push(copy);
        Ok(index)
    }
}
