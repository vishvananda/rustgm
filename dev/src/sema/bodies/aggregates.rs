//! Aggregate constraints publish member selections once for bodies and ownership.
use super::{
    Checker, Constructor, DefId, DefKind, Domain, Error, Expectation, Kind, List, NodeId,
    Operation, Primitive, Target, TermId, Type, TypeId, Work, declarations,
};
use crate::{
    resolve::{
        model::{Access, ItemAdjustment, ItemContext},
        package::ModuleId,
    },
    sema::members::{FieldId, Name, Selection, VariantId},
    syntax::{item::Shape, token_tree::Span},
    types::aggregate,
};

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub receiver: TermId,
    pub name: Name,
}

/// A resolved but inaccessible field is a diagnostic fallback only.
#[derive(Clone, Copy)]
pub(super) struct PrivateField(std::num::NonZeroU32);
impl PrivateField {
    fn new(field: FieldId) -> Option<Self> {
        Some(Self(std::num::NonZeroU32::new(field.0.checked_add(1)?)?))
    }

    fn field(self) -> FieldId {
        FieldId(self.0.get() - 1)
    }
}

pub(super) enum FieldPresence {
    Absent,
    Accessible,
    Private(PrivateField),
}

impl Checker<'_> {
    pub(super) fn selected(&mut self, node: NodeId, operation: Operation) -> Result<(), Error> {
        let key = self.key(node);
        self.facts
            .node_mut(key)
            .ok_or_else(|| {
                super::Declarations::error(self.report, key, "missing aggregate expression fact")
            })?
            .operation = Some(operation);
        Ok(())
    }
    pub(super) fn shape(
        &mut self,
        node: NodeId,
        constructor: Constructor,
        expected: Option<TermId>,
    ) -> Result<TermId, Error> {
        let term = self
            .state
            .infer
            .construct(constructor, &self.state.type_children)
            .map_err(|e| self.error(node, e))?;
        if let Some(expected) = expected {
            // Borrowing can supply a slice element type before reference unsizing.
            if matches!(constructor, Constructor::Array(_))
                && self.contextual_head(node, expected)? == Some(Constructor::Slice)
            {
                let element = self.child(node, expected, 0)?;
                self.shape_equation(node, self.state.type_children[0], element)?;
            } else {
                self.shape_equation(node, term, expected)?;
            }
        }
        self.save(node, term);
        Ok(term)
    }
    pub(super) fn enter_elements(
        &mut self,
        node: NodeId,
        elements: List,
        expectation: Expectation,
    ) -> Result<(), Error> {
        let expected = self.constructor_hint(node, expectation)?;
        let tuple = matches!(self.kind(node), Kind::Tuple(_));
        let unit = self.report.package.unit(self.state.file);
        let count = unit
            .configured
            .ast
            .list(elements)
            .iter()
            .filter(|n| self.active(**n))
            .count();
        self.state.type_children.clear();
        for _ in 0..if tuple { count } else { 1 } {
            let child = self.variable(node, Domain::Any)?;
            self.state.type_children.push(child);
        }
        let constructor = if tuple {
            Constructor::Tuple
        } else {
            Constructor::Array(
                u64::try_from(count).map_err(|_| self.error(node, "too many array elements"))?,
            )
        };
        let term = self.shape(node, constructor, expected)?;
        let mut ordinal = count;
        for child in unit.configured.ast.list(elements).iter().rev().copied() {
            if !self.active(child) {
                continue;
            }
            ordinal -= 1;
            let expected = self.child(node, term, if tuple { ordinal } else { 0 })?;
            if tuple {
                // Later fields observe the context inferred from earlier ones,
                // including whether an existing mutable reference is reborrowed.
                self.state.work.push(Work::CoerceElement(child, expected));
            }
            self.state.work.push(Work::Enter(child, Some(expected)));
        }
        Ok(())
    }
    pub(super) fn finish_elements(
        &mut self,
        node: NodeId,
        elements: List,
    ) -> Result<TermId, Error> {
        let term = self.term(node)?;
        if matches!(self.kind(node), Kind::Tuple(_)) {
            return Ok(term);
        }
        let unit = self.report.package.unit(self.state.file);
        let element = self.child(node, term, 0)?;
        self.advance_projections(node)?;
        let element_unresolved = match self.state.infer.head(&self.facts.types, element) {
            Ok(None) => true,
            Ok(Some(_)) | Err(crate::types::infer::Error::Normalization) => false,
            Err(error) => return Err(self.error(node, error)),
        };
        if element_unresolved {
            let mut common = None;
            for child in unit.configured.ast.list(elements) {
                if !self.active(*child) {
                    continue;
                }
                let current = self.term(*child)?;
                common = Some(if let Some(prior) = common {
                    self.join_types(node, prior, current)?
                } else {
                    current
                });
            }
            if let Some(common) = common {
                // An inferred element can already inhabit a generic call binder.
                self.shape_equation(node, element, common)?;
            }
        }
        let mut reference_hint = false;
        for child in unit.configured.ast.list(elements) {
            if !self.active(*child) {
                continue;
            }
            if reference_hint {
                self.state.reference_expected.insert(*child);
            }
            reference_hint |= matches!(
                self.contextual_head(*child, self.term(*child)?)?,
                Some(Constructor::Reference { .. })
            );
            self.coerce(*child, element)?;
        }
        Ok(term)
    }
    pub(super) fn enter_repeat(
        &mut self,
        node: NodeId,
        value: NodeId,
        count: NodeId,
        expectation: Expectation,
    ) -> Result<(), Error> {
        let expected = self.constructor_hint(node, expectation)?;
        let constructor = if let Some(length) =
            self.facts.const_parameter(self.report, self.key(count))
        {
            if self.facts.types.const_type(length) != Some(TypeId::primitive(Primitive::Usize)) {
                return Err(self.error(count, "array length must be usize"));
            }
            Constructor::ArrayTerm(length)
        } else {
            let count = self.key(count);
            let length = if let Some(&length) = self.facts.array_lengths.get(&count) {
                length
            } else {
                declarations::array_length(self.report, count)?
            };
            Constructor::Array(length)
        };
        let element = self.variable(node, Domain::Any)?;
        self.state.type_children.clear();
        self.state.type_children.push(element);
        let term = self.shape(node, constructor, expected)?;
        let expected = self.child(node, term, 0)?;
        self.state.work.push(Work::Enter(value, Some(expected)));
        Ok(())
    }
    pub(super) fn finish_repeat(&mut self, node: NodeId, value: NodeId) -> Result<TermId, Error> {
        let term = self.term(node)?;
        let element = self.child(node, term, 0)?;
        let mark = self.state.adjustments.len();
        self.coerce(value, element)?;
        if self.head(node, term)? == Some(Constructor::Array(0)) {
            // No element is stored. Keep higher-ranked type compatibility while
            // removing the discarded value's free storage-lifetime obligations.
            for index in mark..self.state.adjustments.len() {
                let original = self
                    .state
                    .pointer_adjustments
                    .get(&index)
                    .map(|pending| pending.view)
                    .or_else(|| {
                        self.state
                            .unsizing_adjustments
                            .get(&index)
                            .map(|pending| pending.view)
                    })
                    .or_else(|| self.state.callable_adjustments.get(&index).copied())
                    .unwrap_or(self.state.adjustments[index].actual);
                let target = self.state.adjustments[index].expected;
                let actual = self.inferred_regions(value, original)?;
                let expected = self.inferred_regions(value, target)?;
                if actual != original || expected != target {
                    self.state
                        .discarded_adjustments
                        .insert(index, (actual, expected));
                }
                self.freshen_unsizing_relations(value, index)?;
            }
        }
        Ok(term)
    }
    pub(super) fn validate_repeat(&mut self, node: NodeId, mut value: NodeId) -> Result<(), Error> {
        let (element, repeats) = match self.facts.types.kind(self.ty(node)?) {
            Some(Type::Array { element, length }) => (element, length > 1),
            Some(Type::ArrayTerm { element, .. }) => (element, true),
            _ => return Err(self.error(node, "repeat has no solved array type")),
        };
        while let Kind::Group(child) = self.kind(value) {
            value = child;
        }
        let inline = matches!(
            self.kind(value),
            Kind::Block {
                flavor: crate::syntax::ast::BlockFlavor::Const,
                ..
            }
        );
        if inline
            && matches!(
                self.facts.types.kind(self.ty(node)?),
                Some(Type::Array { length: 0, .. })
            )
        {
            let source = self.key(value);
            if let Some(registry) = self.facts.inline_constants.as_mut() {
                registry.suppress(source);
            }
        }
        let constant = inline
            || self
                .facts
                .node(self.key(value))
                .and_then(|f| f.reference)
                .is_some_and(|reference| {
                    matches!(reference, Target::Definition(id)
                if self.report.resolution.definitions[id.0 as usize].kind == super::DefKind::Const)
                });
        if constant {
            self.facts.constant_repeats.insert(self.key(node));
        }
        if !repeats || constant {
            return Ok(());
        }
        let mut copy = self
            .state
            .parameter_copies
            .as_mut()
            .unwrap_or(&mut self.facts.copies)
            .demand(
                &self.facts.types,
                &self.facts.aggregates,
                &self.facts.derives,
                element,
            )
            .map_err(|e| self.error(node, e))?
            .copy;
        if !copy && self.facts.source_bindings.is_some() {
            // The body's source Copy requirement for this repeat proves the
            // selected implementation again, with its debts.
            let term = self
                .state
                .infer
                .known(&self.facts.types, element)
                .map_err(|e| self.error(node, e))?;
            copy = self.source_copy_probe(node, term)?;
        }
        if !copy {
            return Err(self.error(node, "repeated array element must implement Copy"));
        }
        Ok(())
    }
    pub(super) fn select_unit_constructor(
        &mut self,
        node: NodeId,
        definition: DefId,
    ) -> Result<(), Error> {
        let Some(variant) = self.facts.members.constructor(definition) else {
            return Ok(());
        };
        if self.facts.members.variants[variant.0 as usize].shape == Shape::Unit {
            self.selected(node, Operation::Construct { variant })?;
        }
        Ok(())
    }
    pub(super) fn constructor(&self, node: NodeId) -> Result<VariantId, Error> {
        let Some(Target::Definition(definition)) =
            self.facts.node(self.key(node)).and_then(|f| f.reference)
        else {
            return Err(self.error(node, "aggregate path requires a resolved constructor"));
        };
        if let Some(variant) = self.facts.members.constructor(definition) {
            return Ok(variant);
        }
        if let Some(Type::Adt(item, _)) =
            self.facts.definitions[definition.0 as usize].and_then(|ty| self.facts.types.kind(ty))
        {
            return self.struct_variant(node, item);
        }
        Err(self.error(node, "path does not name a struct or enum variant"))
    }
    fn struct_variant(&self, node: NodeId, item: crate::types::ItemId) -> Result<VariantId, Error> {
        let definition = &self.report.resolution.definitions[item.0 as usize];
        if definition.kind != DefKind::Struct {
            return Err(self.error(node, "enum fields require a selected variant"));
        }
        let [variant] = self.facts.members.variants(item) else {
            return Err(self.error(node, "missing struct member facts"));
        };
        Ok(*variant)
    }
    pub(super) fn member_name(&mut self, node: NodeId, span: Span) -> Result<Name, Error> {
        let spelling = self
            .report
            .package
            .unit(self.state.file)
            .spelling(span)
            .map_err(|e| self.error(node, e.message))?;
        if spelling.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            if !spelling.bytes().all(|b| b.is_ascii_digit())
                || (spelling.len() > 1 && spelling.starts_with('0'))
            {
                return Err(self.error(node, "tuple field must be an unsuffixed decimal index"));
            }
            return spelling
                .parse::<u32>()
                .map(Name::Index)
                .map_err(|_| self.error(node, "tuple field index overflows"));
        }
        self.facts
            .members
            .names
            .intern(spelling)
            .map(Name::Named)
            .map_err(|e| self.error(node, e))
    }
    pub(super) fn accessible_from(
        &self,
        node: NodeId,
        field: FieldId,
        privacy: ModuleId,
    ) -> Result<(), Error> {
        if self.field_accessible(field, privacy) {
            Ok(())
        } else {
            Err(self.error(node, "aggregate field is private"))
        }
    }
    fn field_accessible(&self, field: FieldId, privacy: ModuleId) -> bool {
        match self.facts.members.fields[field.0 as usize].access {
            Access::ExternalPrivate => false,
            Access::Within(module) => self.report.package.is_descendant(privacy, module),
            Access::Public => true,
        }
    }
    fn field_adjustment(
        &self,
        node: NodeId,
        owner: crate::types::ItemId,
        offset: u32,
    ) -> Result<ItemAdjustment, Error> {
        let context = self.report.package.item_context(self.state.file, offset)?;
        self.report
            .adjust_item(DefId(owner.0), context, self.state.module)
            .map_err(|error| self.error(node, error))
    }
    pub(super) fn select_field(
        &self,
        node: NodeId,
        variant: VariantId,
        name: Name,
        span: Span,
        missing: &'static str,
    ) -> Result<FieldId, Error> {
        let owner = self.facts.members.variants[variant.0 as usize].owner;
        let adjustment = self.field_adjustment(node, owner, span.start)?;
        let context = match name {
            Name::Named(_) => adjustment.context,
            Name::Index(_) => ItemContext::ROOT,
        };
        let field = self
            .facts
            .members
            .field_in(variant, name, context)
            .ok_or_else(|| self.error(node, missing))?;
        self.accessible_from(node, field, adjustment.privacy)?;
        Ok(field)
    }
    pub(super) fn constructor_privacy(
        &self,
        node: NodeId,
        variant: VariantId,
        mut path: NodeId,
    ) -> Result<ModuleId, Error> {
        let owner = self.facts.members.variants[variant.0 as usize].owner;
        let ast = &self.report.package.unit(self.state.file).configured.ast;
        loop {
            match self.kind(path) {
                Kind::Path { segments, .. } => {
                    path = *ast
                        .list(segments)
                        .last()
                        .ok_or_else(|| self.error(node, "empty selected constructor path"))?;
                }
                Kind::Applied { base, .. } => path = base,
                Kind::Qualified { path: suffix, .. } => path = suffix,
                Kind::Name(span, _) => {
                    return Ok(self.field_adjustment(node, owner, span.start)?.privacy);
                }
                _ => return Err(self.error(node, "selected constructor has no identifier syntax")),
            }
        }
    }
    /// The fields a functional update takes from its base keep the constructed
    /// struct's own instance types; the declaration's template names the
    /// struct's parameters, not this body's.
    fn check_update_fields(
        &mut self,
        node: NodeId,
        base: NodeId,
        variant: VariantId,
        term: TermId,
    ) -> Result<(), Error> {
        let variant = self.facts.members.variants[variant.0 as usize];
        let omitted: Vec<u32> = (variant.start..variant.end)
            .filter(|index| !self.state.field_seen[(index - variant.start) as usize])
            .collect();
        let Some(&first) = omitted.first() else {
            return Ok(());
        };
        self.state.update_fields.reserve(omitted.len());
        for &index in &omitted {
            let ty = self.instance_field(node, term, FieldId(index))?;
            self.state.update_fields.push((node, FieldId(index), ty));
        }
        let span = self
            .report
            .package
            .unit(self.state.file)
            .configured
            .ast
            .node(base)
            .span;
        let privacy = self
            .field_adjustment(base, variant.owner, span.start)?
            .privacy;
        self.accessible_from(node, FieldId(first), privacy)?;
        for &index in &omitted[1..] {
            self.accessible_from(node, FieldId(index), privacy)?;
        }
        Ok(())
    }
    pub(super) fn publish_update_fields(&mut self, solved: &crate::types::infer::Solved) {
        if self.state.update_fields.is_empty() {
            return;
        }
        let file = self.state.file;
        let fields = self
            .facts
            .update_fields
            .get_or_insert_with(Default::default);
        for (node, field, term) in self.state.update_fields.drain(..) {
            let key = crate::resolve::unit::NodeKey { file, node };
            fields.insert((key, field), solved.types[term.0 as usize]);
        }
    }
    pub(super) fn enter_struct(
        &mut self,
        node: NodeId,
        path: NodeId,
        fields: List,
        base: Option<NodeId>,
        expectation: Expectation,
    ) -> Result<(), Error> {
        let expected = self.constructor_hint(node, expectation)?;
        let variant_id = self.constructor(path)?;
        let variant = self.facts.members.variants[variant_id.0 as usize];
        if variant.non_exhaustive {
            return Err(self.error(
                node,
                "cannot construct a non-exhaustive struct from another crate",
            ));
        }
        let union = self
            .facts
            .aggregates
            .get(variant.owner)
            .is_some_and(|d| d.kind == aggregate::Kind::Union);
        let term = self.nominal_term(node, path, variant.owner, expected)?;
        let expected = self.unsizing_constructor_context(node, term, expected)?;
        if let Some(expected) = expected {
            self.shape_equation(node, term, expected)?;
        }
        self.save(node, term);
        self.selected(
            node,
            Operation::Construct {
                variant: variant_id,
            },
        )?;
        self.state.field_seen.clear();
        if !union {
            self.state
                .field_seen
                .resize((variant.end - variant.start) as usize, false);
        }
        let mut initialized = 0;
        if let Some(base) = base {
            let definition = self
                .facts
                .aggregates
                .get(variant.owner)
                .ok_or_else(|| self.error(node, "missing aggregate shape"))?;
            if definition.kind != aggregate::Kind::Struct {
                return Err(self.error(node, "functional update requires a struct"));
            }
            self.state.work.push(Work::Enter(base, Some(term)));
        }
        let unit = self.report.package.unit(self.state.file);
        for wrapper in unit.configured.ast.list(fields).iter().rev().copied() {
            if !self.active(wrapper) {
                continue;
            }
            let mut field_node = wrapper;
            while let Kind::Attributed { value, .. } = self.kind(field_node) {
                field_node = value;
            }
            let Kind::FieldInit { name, .. } = self.kind(field_node) else {
                return Err(self.error(field_node, "invalid field initializer"));
            };
            let field_name = self.member_name(field_node, name)?;
            let field = self.select_field(
                field_node,
                variant_id,
                field_name,
                name,
                "unknown aggregate field",
            )?;
            if union {
                initialized += 1;
                if initialized > 1 {
                    return Err(self.error(node, "union initializer requires exactly one field"));
                }
            } else if std::mem::replace(
                &mut self.state.field_seen[(field.0 - variant.start) as usize],
                true,
            ) {
                return Err(self.error(field_node, "duplicate field initializer"));
            }
            self.selected(field_node, Operation::FieldInit { field })?;
            let expected = self.instance_field(field_node, term, field)?;
            self.save(field_node, expected);
            self.state.work.push(Work::Enter(wrapper, Some(expected)));
        }
        if union && initialized != 1 {
            return Err(self.error(node, "union initializer requires exactly one field"));
        }
        if let Some(base) = base {
            self.check_update_fields(node, base, variant_id, term)?;
        }
        if !union && base.is_none() && self.state.field_seen.contains(&false) {
            return Err(self.error(node, "missing aggregate field initializer"));
        }
        Ok(())
    }
    pub(super) fn finish_struct(
        &mut self,
        node: NodeId,
        base: Option<NodeId>,
    ) -> Result<TermId, Error> {
        let term = self.term(node)?;
        if let Some(base) = base {
            self.coerce(base, term)?;
        }
        Ok(term)
    }
    pub(super) fn finish_field_init(
        &mut self,
        node: NodeId,
        value: NodeId,
    ) -> Result<TermId, Error> {
        let Some(Operation::FieldInit { .. }) =
            self.facts.node(self.key(node)).and_then(|f| f.operation)
        else {
            return Err(self.error(node, "missing selected initializer field"));
        };
        let expected = self.term(node)?;
        self.coerce(value, expected)?;
        Ok(expected)
    }
    pub(super) fn field(
        &mut self,
        node: NodeId,
        value: NodeId,
        name: Span,
    ) -> Result<TermId, Error> {
        let mut field = self.prepare_field(node, value, name)?;
        field.receiver = self.autoderef(node, field.receiver)?;
        if self.facts.autoderefs.contains_key(&self.key(node)) {
            self.check_union_receiver(node, value)?;
        }
        self.complete_field(node, field)
    }
    pub(super) fn prepare_field(
        &mut self,
        node: NodeId,
        value: NodeId,
        name: Span,
    ) -> Result<Field, Error> {
        let name = self.member_name(node, name)?;
        let receiver = self.term(value)?;
        Ok(Field { receiver, name })
    }
    pub(super) fn field_dependency(&self, kind: Constructor) -> Option<crate::types::ItemId> {
        let (Constructor::Adt(item, _) | Constructor::AdtArgs(item, _)) = kind else {
            return None;
        };
        let definition = &self.report.resolution.definitions[item.0 as usize];
        (definition.kind == DefKind::Struct
            && definition
                .node
                .is_some_and(|key| self.facts.members.at_node(key).is_none()))
        .then_some(item)
    }
    pub(super) fn complete_field(&mut self, node: NodeId, field: Field) -> Result<TermId, Error> {
        let Field { receiver, name } = field;
        let kind = self.head(node, receiver)?.ok_or_else(|| {
            self.error(node, "field access requires a known tuple or struct type")
        })?;
        let (selection, ty) = match kind {
            Constructor::Tuple => {
                let Name::Index(index) = name else {
                    return Err(self.error(node, "tuple field requires a numeric index"));
                };
                let count = self
                    .state
                    .infer
                    .arity(&self.facts.types, receiver)
                    .map_err(|e| self.error(node, e))?
                    .ok_or_else(|| self.error(node, "tuple field lost its selected arity"))?;
                if index as usize >= count {
                    return Err(self.error(node, "tuple field index is out of range"));
                }
                let ty = self.child(node, receiver, index as usize)?;
                (Selection::Tuple(index), ty)
            }
            Constructor::Adt(item, _) | Constructor::AdtArgs(item, _) => {
                if self
                    .facts
                    .aggregates
                    .get(item)
                    .is_some_and(|d| d.kind == aggregate::Kind::Union)
                {
                    self.check_union_access(node)?;
                }
                let variant = self.struct_variant(node, item)?;
                let Kind::Field { name: span, .. } = self.kind(node) else {
                    return Err(self.error(node, "selected field has no actual access syntax"));
                };
                let field =
                    self.select_field(node, variant, name, span, "unknown aggregate field")?;
                let ty = self.instance_field(node, receiver, field)?;
                (Selection::Nominal(field), ty)
            }
            _ => return Err(self.error(node, "field access requires a known tuple or struct type")),
        };
        let plan = match self
            .facts
            .node(self.key(node))
            .and_then(|fact| fact.operation)
        {
            Some(Operation::Field { field, plan }) if field == selection => plan,
            Some(Operation::Field { .. }) => {
                return Err(self.error(node, "field selection changed its actual published member"));
            }
            _ => None,
        };
        self.selected(
            node,
            Operation::Field {
                field: selection,
                plan,
            },
        )?;
        Ok(ty)
    }

    pub(super) fn present_field(
        &mut self,
        node: NodeId,
        field: Field,
        kind: Constructor,
    ) -> Result<FieldPresence, Error> {
        match kind {
            Constructor::Tuple => {
                let Name::Index(index) = field.name else {
                    return Ok(FieldPresence::Absent);
                };
                let count = self
                    .state
                    .infer
                    .arity(&self.facts.types, field.receiver)
                    .map_err(|e| self.error(node, e))?
                    .ok_or_else(|| self.error(node, "tuple field lost its known actual head"))?;
                Ok(if (index as usize) < count {
                    FieldPresence::Accessible
                } else {
                    FieldPresence::Absent
                })
            }
            Constructor::Adt(item, _) | Constructor::AdtArgs(item, _) => {
                let definition = self
                    .report
                    .resolution
                    .definitions
                    .get(item.0 as usize)
                    .ok_or_else(|| self.error(node, "field owner has an invalid declaration"))?;
                if definition.kind != DefKind::Struct {
                    return Ok(FieldPresence::Absent);
                }
                let variant = self.struct_variant(node, item)?;
                let Kind::Field { name: span, .. } = self.kind(node) else {
                    return Err(self.error(node, "field lookup lost its actual source syntax"));
                };
                let adjustment = self.field_adjustment(node, item, span.start)?;
                let context = match field.name {
                    Name::Named(_) => adjustment.context,
                    Name::Index(_) => ItemContext::ROOT,
                };
                let Some(id) = self.facts.members.field_in(variant, field.name, context) else {
                    return Ok(FieldPresence::Absent);
                };
                if self.field_accessible(id, adjustment.privacy) {
                    Ok(FieldPresence::Accessible)
                } else {
                    PrivateField::new(id)
                        .map(FieldPresence::Private)
                        .ok_or_else(|| self.error(node, "private field identity overflow"))
                }
            }
            _ => Ok(FieldPresence::Absent),
        }
    }
    pub(super) fn validate_private_field(
        &self,
        node: NodeId,
        name: Name,
        private: PrivateField,
    ) -> Result<(), Error> {
        let field = private.field();
        let identity =
            self.facts.members.identity(field).ok_or_else(|| {
                self.error(node, "field discovery lost its actual private candidate")
            })?;
        let owner = crate::types::ItemId(identity.owner.0);
        let variant = self.struct_variant(node, owner)?;
        let Kind::Field { name: span, .. } = self.kind(node) else {
            return Err(self.error(
                node,
                "private field discovery lost its actual source syntax",
            ));
        };
        let adjusted = self.field_adjustment(node, owner, span.start)?;
        let context = match name {
            Name::Named(_) => adjusted.context,
            Name::Index(_) => ItemContext::ROOT,
        };
        if self.facts.members.field_in(variant, name, context) != Some(field)
            || self.field_accessible(field, adjusted.privacy)
        {
            return Err(self.error(node, "field discovery changed its actual private candidate"));
        }
        Ok(())
    }
    pub(super) fn array_index(
        &mut self,
        node: NodeId,
        value: NodeId,
        index: NodeId,
    ) -> Result<TermId, Error> {
        let operand = self.term(value)?;
        if crate::sema::compiler_items::index_available(self.facts) {
            self.indexed_referent(node, operand)?;
        }
        let array = self.autoderef(node, operand)?;
        self.indexed_element(node, value, index, array)
    }
    /// The element an index selects in `array`, the operand's indexed place.
    pub(super) fn indexed_element(
        &mut self,
        node: NodeId,
        value: NodeId,
        index: NodeId,
        array: TermId,
    ) -> Result<TermId, Error> {
        if self.facts.source_bindings.is_some() {
            if matches!(
                self.head(node, array)?,
                Some(
                    Constructor::Array(_)
                        | Constructor::ArrayTerm(_)
                        | Constructor::ArrayInfer(_)
                        | Constructor::Slice
                )
            ) {
                self.state.pending_indexes.insert(node, array);
            }
            return self.source_index_operator(
                node,
                value,
                index,
                array,
                self.mutable_language_place(node),
            );
        }
        let head = self.head(node, array)?;
        if let Some(Constructor::Array(length)) = head
            && let Some((prefix, suffix)) = self.literal_subslice(index, length)?
        {
            let window = self
                .facts
                .register_subslice_window(prefix, suffix)
                .map_err(|error| self.error(node, error))?;
            self.selected(node, Operation::IndexSubslice(window))?;
            let element = self.child(node, array, 0)?;
            return self
                .state
                .infer
                .construct(Constructor::Slice, &[element])
                .map_err(|error| self.error(node, error));
        }
        let operation = match head {
            Some(Constructor::Array(length)) => Some(Operation::Index { length }),
            Some(Constructor::ArrayTerm(_) | Constructor::ArrayInfer(_)) => {
                self.state.pending_indexes.insert(node, array);
                None
            }
            Some(Constructor::Slice) => Some(Operation::IndexSlice),
            _ => {
                use crate::support::language_hooks::Hook;
                let kind = if self.mutable_language_place(node) {
                    Hook::IndexMut
                } else {
                    Hook::Index
                };
                let traits = &self.report.resolution.builtin_traits;
                if traits.language(kind).is_none() {
                    if kind == Hook::IndexMut && traits.language(Hook::Index).is_some() {
                        return Err(self
                            .error(node, "mutable indexing requires an IndexMut implementation"));
                    }
                    return Err(self.error(node, "indexing requires a known array type"));
                }
                return self.language_operator(node, kind, value, Some(index));
            }
        };
        let usize = self.known(node, TypeId::primitive(Primitive::Usize))?;
        self.coerce(index, usize)?;
        if let Some(operation) = operation {
            self.selected(node, operation)?;
        }
        self.child(node, array, 0)
    }
    pub(super) fn publish_index_bounds(
        &mut self,
        solved: &crate::types::infer::Solved,
    ) -> Result<(), Error> {
        for (&node, &array) in &self.state.pending_indexes {
            if self.facts.source_bindings.is_some()
                && !self.source_primitive_index_solved(node, solved)?
            {
                continue;
            }
            let actual = solved.types[array.0 as usize];
            let operation = if matches!(self.facts.types.kind(actual), Some(Type::Slice(_))) {
                Operation::IndexSlice
            } else {
                let length = crate::types::length::Length::of(&self.facts.types, actual)
                    .map_err(|e| self.error(node, e))?;
                match length {
                    crate::types::length::Length::Known(length) => Operation::Index { length },
                    crate::types::length::Length::Parameter(length) => {
                        Operation::IndexParameter { length }
                    }
                }
            };
            let key = self.key(node);
            self.facts
                .node_mut(key)
                .ok_or_else(|| {
                    super::Declarations::error(self.report, key, "missing index selection")
                })?
                .operation = Some(operation);
        }
        self.state.pending_indexes.clear();
        Ok(())
    }
    pub(super) fn assignment_target(
        &self,
        node: NodeId,
        left: NodeId,
    ) -> Result<Option<DefId>, Error> {
        if matches!(
            self.kind(left),
            Kind::Index { .. }
                | Kind::Unary {
                    op: crate::syntax::ast::Unary::Dereference,
                    ..
                }
        ) || self.state.pending_indexes.contains_key(&left)
            || self.facts.node(self.key(left)).is_some_and(|f| {
                matches!(
                    f.operation,
                    Some(
                        Operation::Field { .. }
                            | Operation::Index { .. }
                            | Operation::IndexParameter { .. }
                            | Operation::IndexSlice
                            | Operation::IndexSubslice(_)
                            | Operation::Dereference
                    )
                )
            })
        {
            return Ok(None);
        }
        let Some(Target::Definition(target)) =
            self.facts.node(self.key(left)).and_then(|f| f.reference)
        else {
            return Err(self.error(node, "assignment requires a place"));
        };
        if self.report.resolution.definitions[target.0 as usize].kind == DefKind::Static {
            if !self.mutable_static(target) {
                return Err(self.error(node, "cannot assign to immutable static storage"));
            }
            return Ok(None);
        }
        if !matches!(
            self.report.resolution.definitions[target.0 as usize].kind,
            DefKind::Local | DefKind::Parameter
        ) {
            return Err(self.error(node, "assignment requires a local place"));
        }
        Ok(Some(target))
    }
}
