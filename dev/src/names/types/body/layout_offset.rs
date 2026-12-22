use super::super::layout::OffsetStep;
use super::{Body, IntType, Namespace, Primitive, Result, Shape, Site, Span, Syntax, Value};

impl Body<'_, '_> {
    fn offset_feature(&self, site: Site, name: &str) -> bool {
        let graph = self.checker.graph;
        graph.requests_feature(name)
            || graph.expansion.as_ref().is_some_and(|expanded| {
                expanded.permits_feature(site.file, self.checker.span(site).start, name)
            })
    }

    pub(super) fn layout_offset(&mut self, site: Site, ty: Site, path: Site) -> Result<Value> {
        if !self.offset_feature(site, "builtin_syntax") {
            return Err(self.checker.error(
                site,
                "builtin expression requires the builtin_syntax feature",
            ));
        }
        let mut owner = self.annotation(ty)?;
        let mut cursor = path;
        let mut selectors = Vec::new();
        loop {
            match self.checker.syntax(cursor) {
                Syntax::Field(base, name) => {
                    selectors.push((cursor, name));
                    cursor = cursor.child(base);
                }
                Syntax::Name => {
                    selectors.push((cursor, self.checker.span(cursor)));
                    break;
                }
                Syntax::Literal(_) => {
                    let span = self.checker.span(cursor);
                    let file = self.checker.graph.modules.file(site.file);
                    let mut end = span.end;
                    // A leading tuple path such as `0.1` is initially one float token.
                    for index in file.source.spelling(span).rsplit('.') {
                        if !index.as_bytes().first().is_some_and(u8::is_ascii_digit)
                            || (index.len() > 1 && index.starts_with('0'))
                            || !index.bytes().all(|byte| byte.is_ascii_digit())
                        {
                            return Err(self
                                .checker
                                .error(cursor, "offset_of requires a field path"));
                        }
                        let start = end - u32::try_from(index.len())?;
                        selectors.push((cursor, Span { start, end }));
                        end = start.saturating_sub(1);
                    }
                    break;
                }
                _ => {
                    return Err(self
                        .checker
                        .error(cursor, "offset_of requires a field path"));
                }
            }
        }
        let mut steps = Vec::with_capacity(selectors.len());
        while let Some((field_site, name)) = selectors.pop() {
            let file = self.checker.graph.modules.file(site.file);
            let spelling = file.source.spelling(name);
            owner = match self.shape(owner) {
                (owner, Some(Shape::Tuple(list))) => {
                    let index = spelling
                        .parse::<usize>()
                        .ok()
                        .filter(|&index| {
                            index
                                < self.scratch.terms.list_len(
                                    &self.checker.typed.types,
                                    owner,
                                    list,
                                )
                        })
                        .ok_or_else(|| {
                            self.checker
                                .error(field_site, "invalid offset_of tuple field")
                        })?;
                    steps.push(OffsetStep {
                        variant: 0,
                        field: u32::try_from(index)?,
                    });
                    self.scratch
                        .terms
                        .list_child(&self.checker.typed.types, owner, list, index)
                }
                (owner, Some(Shape::Aggregate(_, nominal, ..))) => {
                    let nominal = &self.checker.typed.aggregates.nominals[nominal as usize];
                    let first = nominal.variants.start;
                    let (variant, field_site, spelling) = if nominal.is_enum {
                        if !self.offset_feature(site, "offset_of_enum") {
                            return Err(self.checker.error(
                                field_site,
                                "offset_of on an enum requires the offset_of_enum feature",
                            ));
                        }
                        let variant = self
                            .checker
                            .graph
                            .names
                            .find(spelling)
                            .map(|name| self.variant_def(field_site, owner, name, Namespace::Type))
                            .transpose()?
                            .flatten()
                            .map(|def| self.checker.typed.aggregates.constructors[&def].1)
                            .ok_or_else(|| {
                                self.checker
                                    .error(field_site, "unknown offset_of enum variant")
                            })?;
                        let (field_site, field) = selectors.pop().ok_or_else(|| {
                            self.checker
                                .error(field_site, "offset_of enum variant requires a field")
                        })?;
                        (variant, field_site, file.source.spelling(field))
                    } else {
                        (first, field_site, spelling)
                    };
                    let field = self
                        .field_name(variant, spelling)
                        .ok_or_else(|| self.checker.error(field_site, "unknown offset_of field"))?;
                    let aggregates = &self.checker.typed.aggregates;
                    self.check_field_access(field_site, aggregates.fields[field as usize].access)?;
                    let start = aggregates.variants[variant as usize].fields.start;
                    steps.push(OffsetStep {
                        variant: variant - first,
                        field: field - start,
                    });
                    self.nominal_field(site, owner, field)?
                }
                _ => {
                    return Err(self
                        .checker
                        .error(field_site, "offset_of requires an aggregate or tuple"));
                }
            };
        }
        let alignment = if let (field, Some(Shape::Aggregate(..) | Shape::Tuple(_))) =
            self.shape(owner)
            && let Some(ty) = field.concrete()
        {
            self.checker.prepare_storage_use(ty)?;
            let typed = &self.checker.typed;
            if typed.types.sized(ty) {
                field
            } else {
                typed
                    .aggregates
                    .terminal_storage(&typed.types, ty)
                    .map_or(field, Into::into)
            }
        } else {
            owner
        };
        match self.shape(alignment).1 {
            Some(Shape::Slice(element)) => {
                if !self.offset_feature(site, "offset_of_slice") {
                    return Err(self.checker.error(
                        site,
                        "offset of a slice field requires the crate's offset_of_slice feature",
                    ));
                }
                // The slice length does not affect the start of the field.
                self.scratch.sized.push((site, element, true));
            }
            Some(Shape::Object(..)) => {
                return Err(self
                    .checker
                    .error(site, "offset field requires a statically known alignment"));
            }
            _ => self.scratch.sized.push((site, owner, true)),
        }
        self.checker
            .typed
            .layout_offsets
            .get_or_insert_with(Box::default)
            .insert(site, steps.into_boxed_slice());
        Ok(Value::new(Primitive::Integer(IntType::Usize).ty()))
    }
}
