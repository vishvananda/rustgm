use super::{
    BodyEvaluation, Checker, DefId, Evaluation, HashMap, HashSet, Key, Missing, NodeId, Result,
    Shape, Site, Task, TypeId, TypedCrate, TypedValue, Value, control, instances, query, site_key,
};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct InlineSource {
    pub(in crate::names::types) parent: Site,
    pub(in crate::names::types) owner: Site,
    pub(in crate::names::types) repeat: Option<NodeId>,
    pub(in crate::names::types) reachable: bool,
}

impl InlineSource {
    pub(in crate::names::types) fn repeat_type(
        self,
        typed: &TypedCrate,
        source: Site,
    ) -> Option<TypeId> {
        typed.facts[source.file.index()][self.repeat?.index()]
    }
}

pub(super) struct InlineValue {
    pub(super) source: Site,
    pub(super) parent: Site,
    pub(super) ty: TypeId,
    pub(super) status: InlineStatus,
}

impl InlineValue {
    pub(super) fn value(&self) -> Option<Value> {
        match self.status {
            InlineStatus::Checked(value) | InlineStatus::Instance(_, value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum InlineStatus {
    Checked(Value),
    Instance(TypeId, Value),
    Template,
    Unreachable,
    EmptyRepeat,
}

#[derive(Default)]
pub(super) struct InlineEvaluation {
    roots: HashSet<Site>,
    values: HashMap<Site, Value>,
    framed_values: Option<Box<HashMap<InlineKey, Value>>>,
    pub(super) indexed_bodies: HashSet<u32>,
    owners: HashMap<Site, Option<InlineOwner>>,
    repeated: Option<Box<RepeatOperands>>,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct InlineKey {
    source: Site,
    context: Option<control::ConstantFrame>,
}

#[derive(Clone, Copy)]
struct InlineOwner {
    facts: u32,
    closed: bool,
    callable: Option<TypeId>,
}

#[derive(Default)]
struct RepeatOperands {
    skipped: HashMap<Site, bool>,
    ancestors: Vec<Site>,
}

pub(in crate::names::types) struct InstanceInline {
    pending: HashMap<Site, Vec<Site>>,
    repeated: bool,
    initializers: Option<HashMap<usize, Value>>,
}

impl RepeatOperands {
    fn skipped(
        &mut self,
        typed: &TypedCrate,
        mut source: Site,
        instance: Option<&instances::Instance>,
    ) -> Result<bool> {
        let sources = typed
            .inline_constants
            .as_ref()
            .ok_or(Missing("inline constant sources"))?;
        let skipped = loop {
            if let Some(&skipped) = self.skipped.get(&source) {
                break skipped;
            }
            let record = *sources
                .get(&source)
                .ok_or(Missing("inline constant source"))?;
            if record.repeat_type(typed, source).is_some_and(|ty| {
                let ty = instance.map_or(ty, |instance| instance.ty(ty));
                matches!(typed.types.get(ty), Shape::Array(_, [0, 0]))
            }) {
                self.skipped.insert(source, true);
                break true;
            }
            if record.parent == source
                || sources
                    .get(&record.parent)
                    .is_none_or(|parent| parent.owner != record.owner)
            {
                break false;
            }
            self.ancestors.push(source);
            source = record.parent;
        };
        self.skipped
            .extend(self.ancestors.drain(..).map(|site| (site, skipped)));
        Ok(skipped)
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn complete_instance_inline_constants(
        &mut self,
        instance: &instances::Instance,
        work: &mut Option<Box<InstanceInline>>,
    ) -> Result<()> {
        let function = *self
            .typed
            .function_body(instance.def)
            .ok_or(Missing("checked function body"))?;
        let work = if let Some(work) = work {
            work
        } else {
            let sources = self
                .typed
                .inline_constants
                .as_ref()
                .ok_or(Missing("inline constant sources"))?;
            let mut pending = HashMap::<_, Vec<_>>::default();
            for value in &self
                .typed
                .data
                .as_ref()
                .ok_or(Missing("constant data"))?
                .inline
            {
                if matches!(value.status, InlineStatus::Template) {
                    pending
                        .entry(
                            sources
                                .get(&value.source)
                                .ok_or(Missing("inline constant source"))?
                                .owner,
                        )
                        .or_default()
                        .push(value.source);
                }
            }
            work.insert(Box::new(InstanceInline {
                pending,
                repeated: sources.values().any(|source| source.repeat.is_some()),
                initializers: None,
            }))
        };
        let Some(sources) = work.pending.get(&function.body) else {
            return Ok(());
        };
        let mut data = self.typed.data.take().ok_or(Missing("constant data"))?;
        let mut added = Vec::new();
        {
            let mut evaluation = Evaluation::with_access(query::Access::Complete(self));
            std::mem::swap(&mut evaluation.products, &mut data.products);
            std::mem::swap(&mut evaluation.associated_values, &mut data.associated);
            evaluation.initializers = work.initializers.take().unwrap_or_else(|| {
                data.named
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| (index, entry.value.value))
                    .collect()
            });
            let key = Key::Body {
                index: function.facts,
                context: BodyEvaluation::Inline,
            };
            evaluation.instance = Some(instance);
            let inline = evaluation.inline.get_or_insert_with(Box::default);
            if work.repeated {
                inline.repeated = Some(Box::default());
            }
            inline.roots.extend(sources.iter().copied());
            for &source in sources {
                if evaluation.skip_inline_repeat(source)? {
                    evaluation.validate(key, source)?;
                    continue;
                }
                evaluation.root(key, source)?;
                let value = evaluation.evaluate_tasks(source, false)?;
                let ty = evaluation.constant_type(source);
                let typed_value = TypedValue { ty, value };
                added.push(typed_value);
                data.instance_inline
                    .get_or_insert_with(Box::default)
                    .insert((instance.symbol, source), typed_value);
            }
            work.initializers = Some(evaluation.initializers);
            data.products = evaluation.products;
            data.associated = evaluation.associated_values;
        }
        self.typed.data = Some(data);
        self.prepare_constant_values(&added)?;
        Ok(())
    }
}

impl TypedCrate {
    pub(super) fn inline_owner(&self, source: Site) -> Result<Site> {
        self.inline_constants
            .as_ref()
            .and_then(|sources| sources.get(&source))
            .map(|record| record.owner)
            .ok_or_else(|| Missing("inline constant source").into())
    }

    pub(in crate::names::types) fn inline_body_sources(
        &self,
    ) -> impl Iterator<Item = Result<(Site, Site, TypeId)>> + '_ {
        self.data.iter().flat_map(|data| {
            data.inline.iter().map(|entry| {
                let owner = self.inline_owner(entry.source)?;
                Ok((owner, entry.source, entry.ty))
            })
        })
    }
}

impl Evaluation<'_, '_> {
    fn skip_inline_repeat(&mut self, source: Site) -> Result<bool> {
        self.inline
            .as_mut()
            .and_then(|inline| inline.repeated.as_mut())
            .map_or(Ok(false), |repeat| {
                repeat.skipped(&self.checker.typed, source, self.instance)
            })
    }

    pub(super) fn prepare_inline_constants(&mut self) {
        let typed = &self.checker.typed;
        let Some(sources) = &typed.inline_constants else {
            return;
        };
        let functions = typed
            .functions
            .iter()
            .chain(&typed.closures)
            .map(|function| {
                (
                    function.body,
                    InlineOwner {
                        facts: function.facts,
                        closed: !typed.templates.contains_key(&function.def),
                        callable: if matches!(
                            typed.types.get(function.signature),
                            Shape::Function { binders: 1.., .. }
                        ) || typed
                            .contracts
                            .body_universals
                            .get(&function.def)
                            .is_some_and(|&arity| arity != 0)
                        {
                            typed
                                .definitions
                                .get(function.def.index())
                                .copied()
                                .flatten()
                        } else {
                            None
                        },
                    },
                )
            });
        let initializers = typed.initializers.iter().map(|init| {
            (
                init.value,
                InlineOwner {
                    facts: init.facts,
                    closed: typed.traits.constant_owner(init.def).is_none(),
                    callable: None,
                },
            )
        });
        let work = self.inline.get_or_insert_with(Box::default);
        work.owners
            .extend(sources.values().map(|record| (record.owner, None)));
        for (site, owner) in functions.chain(initializers) {
            if let Some(slot) = work.owners.get_mut(&site) {
                *slot = Some(owner);
            }
        }
        if sources.values().any(|source| source.repeat.is_some()) {
            work.repeated = Some(Box::default());
        }
        work.roots
            .extend(sources.iter().filter_map(|(&source, record)| {
                let owner = work.owners.get(&record.owner).copied().flatten()?;
                (owner.closed && record.reachable).then_some(source)
            }));
    }

    pub(super) fn inline_block(&mut self, source: Site) -> Result<bool> {
        let context = self
            .control
            .as_ref()
            .and_then(|control| control.calls.last().map(|&(_, frame)| frame));
        let queried = matches!(self.checker, query::Access::Query(_))
            && context.is_none()
            && self
                .checker
                .typed
                .inline_constants
                .as_ref()
                .is_some_and(|sites| sites.contains_key(&source));
        let closed = queried
            || self
                .inline
                .as_ref()
                .is_some_and(|work| work.roots.contains(&source));
        if !(closed
            || context.is_some()
                && self
                    .checker
                    .typed
                    .inline_constants
                    .as_ref()
                    .is_some_and(|sources| sources.contains_key(&source)))
        {
            self.tasks.push(Task::ValidateInline(source));
            return Ok(false);
        }
        let key = InlineKey {
            source,
            context: if closed && self.instance.is_none() {
                None
            } else {
                context
            },
        };
        let inline = self.inline.get_or_insert_with(Box::default);
        let cached = if key.context.is_some() {
            inline
                .framed_values
                .as_ref()
                .and_then(|values| values.get(&key))
        } else {
            inline.values.get(&source)
        };
        if let Some(&value) = cached {
            self.values.push(value);
            return Ok(true);
        }
        if !self.active.insert(Key::Inline(key)) {
            let root = self.const_callable_body().unwrap_or(source);
            return Err(self
                .checker
                .error(root, "cycle in anonymous constant instance values"));
        }
        self.tasks.push(Task::CompleteInline(key));
        Ok(false)
    }

    pub(super) fn validate_inline_storage(&mut self, source: Site) -> Result<()> {
        let value = *self.values.last().ok_or(Missing("operand"))?;
        if (self.lifetimes.has_transient_borrows || self.checker.graph.atomic.is_some())
            && !matches!(value, Value::Scalar(_) | Value::Variant(_))
        {
            let ty = self.specialized_constant_type(source)?;
            self.validate_retained_storage(source, ty, value)?;
        }
        Ok(())
    }

    pub(super) fn finish_inline(&mut self, key: InlineKey) -> Result<()> {
        // The value crosses an initializer boundary even when its caller discards it.
        self.validate_inline_storage(key.source)?;
        self.active.remove(&Key::Inline(key));
        let value = *self.values.last().ok_or(Missing("operand"))?;
        self.products.share(value);
        let inline = self
            .inline
            .as_mut()
            .ok_or(Missing("inline evaluation state"))?;
        if key.context.is_some() {
            inline
                .framed_values
                .get_or_insert_with(Box::default)
                .insert(key, value);
        } else {
            inline.values.insert(key.source, value);
        }
        Ok(())
    }

    pub(super) fn complete_inline_constants(&mut self) -> Result<(Vec<InlineValue>, usize)> {
        let Some(sources) = &self.checker.typed.inline_constants else {
            return Ok((Vec::new(), 0));
        };
        let mut ordered: Vec<_> = sources
            .iter()
            .map(|(&site, &record)| (site, record))
            .collect();
        ordered.sort_unstable_by_key(|&(site, _)| site_key(site));
        let mut values = Vec::with_capacity(ordered.len());
        let mut body_count = 0;
        for (source, record) in ordered {
            let owner = self
                .inline
                .as_ref()
                .and_then(|inline| inline.owners.get(&record.owner).copied().flatten());
            let suppressed = self.skip_inline_repeat(source)?;
            // Suppression removes execution. Its source body still occupies
            // a declaration ordinal, like a closed initializer.
            if suppressed || owner.is_some_and(|owner| owner.closed && owner.callable.is_none()) {
                body_count += 1;
            }
            let mut status = if !record.reachable {
                InlineStatus::Unreachable
            } else if suppressed {
                InlineStatus::EmptyRepeat
            } else {
                InlineStatus::Template
            };
            if let Some(value) = self
                .inline
                .as_ref()
                .and_then(|inline| inline.values.get(&source))
                .copied()
            {
                status = InlineStatus::Checked(value);
            } else if let Some(owner) = owner {
                let key = Key::Body {
                    index: owner.facts,
                    context: BodyEvaluation::Inline,
                };
                // The type view needs a closure's signature and capture
                // checks, but does not demand the environment's bytes.
                // Named initializers and value consumers still evaluate it.
                let defer_environment = self.checker.listing.types
                    && matches!(
                        self.checker.typed.types.get(self.constant_type(source)),
                        Shape::Closure(..)
                    );
                if owner.closed && !defer_environment && matches!(status, InlineStatus::Template) {
                    self.root(key, source)?;
                    let evaluated = self.evaluate_tasks(source, false)?;
                    status = owner
                        .callable
                        .map_or(InlineStatus::Checked(evaluated), |item| {
                            InlineStatus::Instance(item, evaluated)
                        });
                } else {
                    self.index_facts(key)?;
                    self.validate(key, source)?;
                }
            }
            values.push(InlineValue {
                source,
                parent: record.parent,
                ty: self.constant_type(source),
                status,
            });
        }
        Ok((values, body_count))
    }

    pub(super) fn take_queried_inline(&mut self) -> HashMap<Site, Value> {
        self.inline
            .as_mut()
            .map_or_else(HashMap::default, |inline| {
                std::mem::take(&mut inline.values)
            })
    }

    pub(super) fn use_queried_inline(&mut self, values: HashMap<Site, Value>) {
        if !values.is_empty() {
            self.inline.get_or_insert_with(Box::default).values = values;
        }
    }

    pub(super) fn validate_inline_local(
        &self,
        root: Site,
        use_site: Site,
        def: DefId,
    ) -> Result<()> {
        let original = self.checker.graph.def(def).source_site()?;
        if self.checker.site_contains(root, original) {
            Ok(())
        } else {
            Err(self
                .checker
                .error(use_site, "unsupported value declaration"))
        }
    }
}
