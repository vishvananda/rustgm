use std::ops::Range;

use super::{
    Children, Derives, HashSet, Implementation, Item, ItemKind, Names, NodeId, Role, Shape, Site,
    Span, Syntax, Write, load, projection_bounds,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::expansion) enum Standard {
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    ConstParamTy,
}

pub(super) struct Subject {
    cases: Vec<Case>,
    fields: Vec<Field>,
    pub(super) projections: Vec<Span>,
    enum_: bool,
    packed: bool,
}

struct Case {
    name: Span,
    variant: Option<NodeId>,
    shape: Shape,
    fields: Range<usize>,
}

struct Field {
    name: Option<Span>,
    ty: NodeId,
}

impl Subject {
    pub(super) fn new(file: &load::File, item: &Item, packed: bool, names: &mut Names) -> Self {
        let mut subject = Self {
            cases: Vec::new(),
            fields: Vec::new(),
            projections: Vec::new(),
            enum_: false,
            packed,
        };
        match item.kind {
            ItemKind::Struct(shape, fields) => {
                subject.case(file, item.name.unwrap(), None, shape, fields);
            }
            ItemKind::Union(fields) => {
                subject.case(file, item.name.unwrap(), None, Shape::Record, fields);
            }
            ItemKind::Enum(variants) => {
                subject.enum_ = true;
                for node in file
                    .arena
                    .children(variants)
                    .filter_map(|node| file.unwrap(node))
                {
                    let Syntax::Variant(id) = file.arena.node(node).kind else {
                        unreachable!()
                    };
                    let variant = &file.arena.items.variants[id as usize];
                    subject.case(
                        file,
                        variant.name,
                        Some(node),
                        variant.shape,
                        variant.fields,
                    );
                }
            }
            _ => unreachable!(),
        }
        subject.projections = projection_bounds::collect(
            file,
            item,
            names,
            subject.fields.iter().map(|field| field.ty),
        );
        subject
    }

    fn case(
        &mut self,
        file: &load::File,
        name: Span,
        variant: Option<NodeId>,
        shape: Shape,
        fields: Children,
    ) {
        let start = self.fields.len();
        self.fields.extend(
            file.arena
                .children(fields)
                .filter_map(|node| file.unwrap(node))
                .map(|node| {
                    let (name, _, ty) = file.arena.node(node).kind.field().unwrap();
                    Field { name, ty }
                }),
        );
        self.cases.push(Case {
            name,
            variant,
            shape,
            fields: start..self.fields.len(),
        });
    }

    fn fields(&self, case: &Case) -> &[Field] {
        &self.fields[case.fields.clone()]
    }
}

impl Standard {
    pub(in crate::names::expansion) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Debug" => Self::Debug,
            "Default" => Self::Default,
            "PartialEq" => Self::PartialEq,
            "Eq" => Self::Eq,
            "PartialOrd" => Self::PartialOrd,
            "Ord" => Self::Ord,
            "Hash" => Self::Hash,
            "ConstParamTy" => Self::ConstParamTy,
            _ => return None,
        })
    }

    fn path(self) -> &'static str {
        match self {
            Self::Debug => "fmt::Debug",
            Self::Default => "default::Default",
            Self::PartialEq => "cmp::PartialEq",
            Self::Eq => "cmp::Eq",
            Self::PartialOrd => "cmp::PartialOrd",
            Self::Ord => "cmp::Ord",
            Self::Hash => "hash::Hash",
            Self::ConstParamTy => unreachable!(),
        }
    }

    fn trait_ref(self, out: &mut Implementation, subject: &str) {
        out.library(self.path());
        if matches!(self, Self::PartialEq | Self::PartialOrd) {
            write!(out.text, "<{subject}>").unwrap();
        }
    }

    pub(super) fn implementation(
        self,
        file: &load::File,
        item: &Item,
        site: Site,
        subject: &Subject,
        derives: &Derives,
        (constant, has_discriminant): (bool, bool),
    ) -> std::result::Result<Implementation, &'static str> {
        let mut output = Implementation::new();
        if self == Self::ConstParamTy {
            if constant {
                return Err("ConstParamTy derive does not support const implementations");
            }
            output.header(
                file,
                item,
                |out, _| {
                    out.library("cmp::Eq");
                    out.text.push_str(" + ");
                    out.role(Role::ConstParamTy);
                },
                |out| out.role(Role::ConstParamTy),
                (true, false),
                &subject.projections,
            );
            output.text.push('}');
            return Ok(output);
        }
        if self == Self::PartialEq {
            output.header(
                file,
                item,
                |out, subject| self.trait_ref(out, subject),
                |out| out.role(Role::StructuralPartialEq),
                (true, false),
                &subject.projections,
            );
            output.text.push('}');
        }
        let default_variant = self == Self::Default && subject.enum_;
        output.header(
            file,
            item,
            |out, parameter| {
                if constant {
                    out.text.push_str("[const] ");
                }
                self.trait_ref(out, parameter);
                if subject.packed && self != Self::Default {
                    out.text.push_str(" + ");
                    out.role(Role::Copy);
                }
            },
            |out| self.trait_ref(out, "Self"),
            (!default_variant, constant),
            &subject.projections,
        );
        let mut writer = Body {
            file,
            subject,
            output: &mut output,
        };
        match self {
            Self::Debug => writer.debug(),
            Self::Default => writer.default(site, derives)?,
            Self::Eq => writer.assert_eq(),
            Self::PartialEq | Self::PartialOrd | Self::Ord => {
                writer.compare(self, has_discriminant);
            }
            Self::Hash => writer.hash(item),
            Self::ConstParamTy => unreachable!(),
        }
        output.text.push('}');
        Ok(output)
    }
}

struct Body<'a> {
    file: &'a load::File,
    subject: &'a Subject,
    output: &'a mut Implementation,
}

impl Body<'_> {
    fn pattern(&mut self, case: &Case, prefix: &str) {
        let name = self.file.source.spelling(case.name);
        let out = &mut self.output.text;
        write!(out, "&Self::{name}").unwrap();
        let Some((open, close)) = delimiters(case.shape) else {
            return;
        };
        out.push(open);
        for (index, field) in self.subject.fields(case).iter().enumerate() {
            if let Some(name) = field.name {
                write!(out, "{}:", self.file.source.spelling(name)).unwrap();
            }
            write!(out, "ref {prefix}{index},").unwrap();
        }
        out.push(close);
    }

    fn operand(&mut self, field: &Field, index: usize, source: &str, binding: &str) {
        let out = &mut self.output.text;
        if self.subject.enum_ {
            write!(out, "{binding}{index}").unwrap();
            return;
        }
        out.push_str(if self.subject.packed { "&{" } else { "&" });
        write!(out, "{source}.").unwrap();
        if let Some(name) = field.name {
            out.push_str(self.file.source.spelling(name));
        } else {
            write!(out, "{index}").unwrap();
        }
        if self.subject.packed {
            out.push('}');
        }
    }

    fn debug(&mut self) {
        self.output
            .text
            .push_str("#[inline] fn fmt(&self, __f: &mut ");
        self.output.library("fmt::Formatter");
        self.output.text.push_str("<'_>) -> ");
        self.output.library("fmt::Result");
        self.output.text.push_str("{");
        if self.subject.cases.is_empty() {
            self.output.text.push_str("match *self {} }");
            return;
        }
        if self.subject.enum_ {
            self.output.text.push_str("match self {");
        }
        for case in &self.subject.cases {
            if self.subject.enum_ {
                self.pattern(case, "__a");
                self.output.text.push_str("=>");
            }
            self.debug_case(case);
            if self.subject.enum_ {
                self.output.text.push(',');
            }
        }
        if self.subject.enum_ {
            self.output.text.push('}');
        }
        self.output.text.push('}');
    }

    fn debug_case(&mut self, case: &Case) {
        let name = unraw(self.file.source.spelling(case.name));
        let fields = self.subject.fields(case);
        let record = matches!(case.shape, Shape::Record);
        self.output.library("fmt::Formatter::");
        let out = &mut self.output.text;
        if fields.is_empty() {
            write!(out, "write_str(__f,{name:?})").unwrap();
            return;
        }
        out.push_str(if record {
            "debug_struct_field"
        } else {
            "debug_tuple_field"
        });
        let array = fields.len() > 5;
        if array {
            out.push('s');
        } else {
            write!(out, "{}", fields.len()).unwrap();
        }
        write!(out, "_finish(__f,{name:?},").unwrap();
        if array {
            if record {
                out.push_str("&[");
                for field in fields {
                    let name = unraw(self.file.source.spelling(field.name.unwrap()));
                    write!(out, "{name:?},").unwrap();
                }
                out.push_str("],");
            }
            out.push_str("&[");
        }
        for (index, field) in fields.iter().enumerate() {
            if let Some(name) = field.name.filter(|_| !array) {
                let name = unraw(self.file.source.spelling(name));
                write!(self.output.text, "{name:?},").unwrap();
            }
            if index + 1 == fields.len() {
                self.output.text.push('&');
            }
            self.operand(field, index, "self", "__a");
            self.output.text.push(',');
        }
        self.output.text.push_str(if array { "])" } else { ")" });
    }

    fn default(&mut self, site: Site, derives: &Derives) -> std::result::Result<(), &'static str> {
        self.output
            .text
            .push_str("#[inline] fn default() -> Self {");
        if self.subject.enum_ {
            let mut defaults = self.subject.cases.iter().filter(|case| {
                derives.defaults.contains(&Site {
                    node: case.variant.unwrap(),
                    ..site
                })
            });
            let case = defaults
                .next()
                .ok_or("Default derive on an enum requires a default variant")?;
            if defaults.next().is_some() {
                return Err("Default derive requires exactly one default variant");
            }
            if !matches!(case.shape, Shape::Unit)
                || derives.non_exhaustive.contains(&Site {
                    node: case.variant.unwrap(),
                    ..site
                })
            {
                return Err(
                    "Default derive requires a unit default variant with exhaustive fields",
                );
            }
            write!(
                self.output.text,
                "Self::{}",
                self.file.source.spelling(case.name)
            )
            .unwrap();
        } else {
            let case = &self.subject.cases[0];
            self.output
                .text
                .push_str(self.file.source.spelling(case.name));
            if let Some((open, close)) = delimiters(case.shape) {
                self.output.text.push(open);
                for field in self.subject.fields(case) {
                    if let Some(name) = field.name {
                        write!(self.output.text, "{}:", self.file.source.spelling(name)).unwrap();
                    }
                    self.output.library("default::Default::default");
                    self.output.text.push_str("(),");
                }
                self.output.text.push(close);
            }
        }
        self.output.text.push('}');
        Ok(())
    }

    fn assert_eq(&mut self) {
        self.output
            .text
            .push_str("#[inline] fn assert_fields_are_eq(&self) {");
        let mut seen = HashSet::default();
        for field in &self.subject.fields {
            let ty = self.file.source.spelling(self.file.span(field.ty));
            if seen.insert(ty) {
                self.output.text.push_str("let _: ");
                self.output.library("cmp::AssertParamIsEq");
                write!(self.output.text, "<{ty}>;").unwrap();
            }
        }
        self.output.text.push('}');
    }

    fn compare(&mut self, kind: Standard, has_discriminant: bool) {
        let name = match kind {
            Standard::PartialEq => "eq",
            Standard::PartialOrd => "partial_cmp",
            Standard::Ord => "cmp",
            _ => unreachable!(),
        };
        write!(
            self.output.text,
            "#[inline] fn {name}(&self, __other: &Self) -> "
        )
        .unwrap();
        match kind {
            Standard::PartialEq => self.output.text.push_str("bool"),
            Standard::Ord => self.output.library("cmp::Ordering"),
            Standard::PartialOrd => {
                self.output.library("option::Option");
                self.output.text.push('<');
                self.output.library("cmp::Ordering");
                self.output.text.push('>');
            }
            _ => unreachable!(),
        }
        self.output.text.push('{');
        if self.subject.cases.is_empty() {
            self.output.text.push_str("match *self {} }");
            return;
        }
        // In fieldless enums the discriminant determines equality and order.
        // Small source providers need not export discriminant_value.
        if self.subject.enum_
            && self.subject.cases.len() > 1
            && self.subject.fields.is_empty()
            && has_discriminant
        {
            self.compare_discriminants(kind, name);
            self.output.text.push('}');
            return;
        }
        if self.subject.enum_ {
            self.output.text.push_str("match (self, __other) {");
        }
        for case in &self.subject.cases {
            if self.subject.enum_ {
                self.output.text.push('(');
                self.pattern(case, "__a");
                self.output.text.push(',');
                self.pattern(case, "__b");
                self.output.text.push_str(")=>");
            }
            self.compare_fields(case, kind, name);
            if self.subject.enum_ {
                self.output.text.push(',');
            }
        }
        if self.subject.enum_ {
            if self.subject.cases.len() > 1 {
                self.output.text.push_str("_=>");
                if kind == Standard::PartialEq {
                    self.output.text.push_str("false,");
                } else {
                    self.compare_discriminants(kind, name);
                    self.output.text.push(',');
                }
            }
            self.output.text.push('}');
        }
        self.output.text.push('}');
    }

    fn compare_discriminants(&mut self, kind: Standard, name: &str) {
        if kind == Standard::PartialEq {
            self.discriminant("", "self");
            self.output.text.push_str(" == ");
            self.discriminant("", "__other");
        } else {
            self.compare_call(kind, name);
            self.discriminant("&", "self");
            self.output.text.push(',');
            self.discriminant("&", "__other");
            self.output.text.push(')');
        }
    }

    fn compare_call(&mut self, kind: Standard, name: &str) {
        self.output.library(kind.path());
        write!(self.output.text, "::{name}(").unwrap();
    }

    fn compare_fields(&mut self, case: &Case, kind: Standard, name: &str) {
        let fields = self.subject.fields(case);
        if fields.is_empty() {
            self.equal(kind);
            return;
        }
        for (index, field) in fields.iter().enumerate() {
            let last = index + 1 == fields.len();
            if kind != Standard::PartialEq && !last {
                self.output.text.push_str("match ");
            }
            self.compare_call(kind, name);
            self.operand(field, index, "self", "__a");
            self.output.text.push(',');
            self.operand(field, index, "__other", "__b");
            self.output.text.push(')');
            if !last {
                if kind == Standard::PartialEq {
                    self.output.text.push_str(" && ");
                } else {
                    self.output.text.push('{');
                    self.equal(kind);
                    self.output.text.push_str("=>");
                }
            }
        }
        if kind != Standard::PartialEq {
            for _ in 1..fields.len() {
                self.output.text.push_str(", __cmp => __cmp }");
            }
        }
    }

    fn equal(&mut self, kind: Standard) {
        if kind == Standard::PartialEq {
            self.output.text.push_str("true");
            return;
        }
        if kind == Standard::PartialOrd {
            self.output.library("option::Option::Some");
            self.output.text.push('(');
        }
        self.output.library("cmp::Ordering::Equal");
        if kind == Standard::PartialOrd {
            self.output.text.push(')');
        }
    }

    fn discriminant(&mut self, borrow: &str, value: &str) {
        self.output.text.push_str(borrow);
        self.output.library("intrinsics::discriminant_value");
        self.output.text.push('(');
        self.output.text.push_str(value);
        self.output.text.push(')');
    }

    fn hash(&mut self, item: &Item) {
        let suffix = self
            .file
            .arena
            .children(item.generics)
            .filter_map(|node| {
                let Syntax::Generic(id) = self.file.arena.node(self.file.unwrap(node)?).kind else {
                    unreachable!()
                };
                let parameter = &self.file.arena.items.generics[id as usize];
                unraw(self.file.source.spelling(parameter.name))
                    .strip_prefix("__derive_hasher_")?
                    .parse::<u32>()
                    .ok()
            })
            .max()
            .map_or(0, |suffix| u64::from(suffix) + 1);
        write!(
            self.output.text,
            "#[inline] fn hash<__derive_hasher_{suffix}: "
        )
        .unwrap();
        self.output.library("hash::Hasher");
        write!(
            self.output.text,
            ">(&self, __state: &mut __derive_hasher_{suffix}) {{"
        )
        .unwrap();
        if self.subject.cases.is_empty() {
            self.output.text.push_str("match *self {} }");
            return;
        }
        if self.subject.enum_ {
            if self.subject.cases.len() > 1 {
                self.output.library("hash::Hash::hash");
                self.output.text.push('(');
                self.discriminant("&", "self");
                self.output.text.push_str(", __state);");
            }
            self.output.text.push_str("match self {");
        }
        for case in &self.subject.cases {
            if self.subject.enum_ {
                self.pattern(case, "__a");
                self.output.text.push_str("=>{");
            }
            for (index, field) in self.subject.fields(case).iter().enumerate() {
                self.output.library("hash::Hash::hash");
                self.output.text.push('(');
                self.operand(field, index, "self", "__a");
                self.output.text.push_str(", __state);");
            }
            if self.subject.enum_ {
                self.output.text.push_str("},");
            }
        }
        if self.subject.enum_ {
            self.output.text.push('}');
        }
        self.output.text.push('}');
    }
}

pub(super) fn delimiters(shape: Shape) -> Option<(char, char)> {
    match shape {
        Shape::Unit => None,
        Shape::Record => Some(('{', '}')),
        Shape::Tuple => Some(('(', ')')),
    }
}

fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}
