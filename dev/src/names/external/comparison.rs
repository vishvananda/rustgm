use super::{
    BinaryOp, DefId, FileId, Graph, Key, Kind, Namespace, OptionHeader, Resolver, ScopeId, Site,
    VariantHeader,
};
use crate::source::Missing;

#[derive(Clone, Copy, core::cmp::PartialEq, core::cmp::Eq)]
pub(in crate::names) enum ComparisonTrait {
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
}

use ComparisonTrait::{Eq, Ord, PartialEq, PartialOrd};

impl ComparisonTrait {
    pub(in crate::names) const ALL: [Self; 4] = [PartialEq, Eq, PartialOrd, Ord];

    pub(in crate::names) fn named(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == word)
    }

    fn name(self) -> &'static str {
        match self {
            PartialEq => "PartialEq",
            Eq => "Eq",
            PartialOrd => "PartialOrd",
            Ord => "Ord",
        }
    }

    pub(in crate::names) fn methods(self) -> &'static [ComparisonMethod] {
        use ComparisonMethod::{
            Clamp, Compare, Equal, Greater, GreaterEqual, Less, LessEqual, Max, Min, NotEqual,
            PartialCompare,
        };
        match self {
            PartialEq => &[Equal, NotEqual],
            Eq => &[],
            PartialOrd => &[PartialCompare, Less, LessEqual, Greater, GreaterEqual],
            Ord => &[Compare, Min, Max, Clamp],
        }
    }
}

#[derive(Clone, Copy, core::cmp::PartialEq, core::cmp::Eq)]
pub(in crate::names) enum ComparisonMethod {
    Equal,
    NotEqual,
    PartialCompare,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Compare,
    Min,
    Max,
    Clamp,
}

impl ComparisonMethod {
    pub(in crate::names) fn named(word: &str) -> Option<Self> {
        Some(match word {
            "eq" => Self::Equal,
            "ne" => Self::NotEqual,
            "partial_cmp" => Self::PartialCompare,
            "lt" => Self::Less,
            "le" => Self::LessEqual,
            "gt" => Self::Greater,
            "ge" => Self::GreaterEqual,
            "cmp" => Self::Compare,
            "min" => Self::Min,
            "max" => Self::Max,
            "clamp" => Self::Clamp,
            _ => return None,
        })
    }

    pub(in crate::names) fn name(self) -> &'static str {
        use ComparisonMethod::{
            Clamp, Compare, Equal, Greater, GreaterEqual, Less, LessEqual, Max, Min, NotEqual,
            PartialCompare,
        };
        match self {
            Equal => "eq",
            NotEqual => "ne",
            PartialCompare => "partial_cmp",
            Less => "lt",
            LessEqual => "le",
            Greater => "gt",
            GreaterEqual => "ge",
            Compare => "cmp",
            Min => "min",
            Max => "max",
            Clamp => "clamp",
        }
    }

    pub(in crate::names) fn owner(self) -> ComparisonTrait {
        match self {
            Self::Equal | Self::NotEqual => PartialEq,
            Self::Compare | Self::Min | Self::Max | Self::Clamp => Ord,
            _ => PartialOrd,
        }
    }

    pub(in crate::names) fn owned(self) -> bool {
        matches!(self, Self::Min | Self::Max | Self::Clamp)
    }

    pub(in crate::names) fn required(self) -> bool {
        matches!(self, Self::Equal | Self::PartialCompare | Self::Compare)
    }

    pub(in crate::names) fn binary(self) -> Option<BinaryOp> {
        use BinaryOp::{Eq, Ge, Gt, Le, Lt, Ne};
        Some(match self {
            Self::Equal => Eq,
            Self::NotEqual => Ne,
            Self::Less => Lt,
            Self::LessEqual => Le,
            Self::Greater => Gt,
            Self::GreaterEqual => Ge,
            _ => return None,
        })
    }

    pub(in crate::names) fn from_binary(op: BinaryOp) -> Option<Self> {
        use BinaryOp::{Eq, Ge, Gt, Le, Lt, Ne};
        Some(match op {
            Eq => Self::Equal,
            Ne => Self::NotEqual,
            Lt => Self::Less,
            Le => Self::LessEqual,
            Gt => Self::Greater,
            Ge => Self::GreaterEqual,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub(in crate::names) struct ComparisonDeclaration {
    pub(in crate::names) definition: DefId,
    pub(in crate::names) subject: DefId,
    pub(in crate::names) rhs: Option<DefId>,
}

pub(in crate::names) struct ComparisonHeader {
    scope: ScopeId,
    ordering: Option<(DefId, [VariantHeader; 3])>,
    pub(in crate::names) option: Option<OptionHeader>,
    pub(in crate::names) source: Site,
    pub(in crate::names) explicit: bool,
    declarations: [Option<ComparisonDeclaration>; 4],
    methods: [Option<(DefId, usize)>; 11],
}

impl ComparisonHeader {
    pub(in crate::names) fn declarations(
        &self,
    ) -> impl Iterator<Item = (ComparisonTrait, ComparisonDeclaration)> + '_ {
        ComparisonTrait::ALL
            .into_iter()
            .zip(self.declarations)
            .filter_map(|(kind, declaration)| declaration.map(|declaration| (kind, declaration)))
    }

    pub(in crate::names) fn declaration(
        &self,
        kind: ComparisonTrait,
    ) -> Option<ComparisonDeclaration> {
        self.declarations[kind as usize]
    }

    pub(in crate::names) fn ordering(&self) -> Result<(DefId, [VariantHeader; 3]), Missing> {
        self.ordering.ok_or(Missing("Ordering header"))
    }

    pub(in crate::names) fn ordering_def(&self) -> Option<DefId> {
        self.ordering.map(|(def, _)| def)
    }

    pub(in crate::names) fn trait_kind(&self, def: DefId) -> Option<ComparisonTrait> {
        self.declarations()
            .find_map(|(kind, declaration)| (declaration.definition == def).then_some(kind))
    }

    pub(in crate::names) fn method(&self, method: ComparisonMethod) -> Result<DefId, Missing> {
        self.methods[method as usize]
            .map(|row| row.0)
            .ok_or(Missing("comparison method"))
    }

    pub(in crate::names) fn method_kind(&self, def: DefId) -> Option<ComparisonMethod> {
        let mut index = self
            .methods
            .iter()
            .position(|entry| entry.is_some_and(|(method, _)| method == def))?;
        for kind in ComparisonTrait::ALL {
            if let Some(&method) = kind.methods().get(index) {
                return Some(method);
            }
            index -= kind.methods().len();
        }
        unreachable!()
    }

    pub(in crate::names) fn method_ordinals(&self) -> impl Iterator<Item = (DefId, usize)> + '_ {
        self.methods.iter().flatten().copied()
    }
}

impl Graph {
    pub(in crate::names) fn has_comparison_methods(&self) -> bool {
        self.comparison
            .as_ref()
            .is_some_and(|header| header.declaration(PartialEq).is_some())
    }
}

impl Resolver {
    pub(super) fn finish_derived_comparison(&mut self) {
        use crate::syntax::{Syntax, configuration::NameAttribute, items::ItemKind};
        if self.graph.has_source_sysroot()
            || self
                .graph
                .comparison
                .as_ref()
                .is_some_and(|header| header.declaration(Eq).is_some())
        {
            return;
        }
        let mut derive = None;
        for (index, file) in self.graph.modules.files.iter().enumerate() {
            for &(node, attribute) in &file.configuration.name_attributes {
                let NameAttribute::Derive { group, path_start } = attribute else {
                    continue;
                };
                let site = Site {
                    file: FileId::new(index),
                    node,
                };
                let Some(owner) = self.graph.unwrapped(site) else {
                    continue;
                };
                let Syntax::Item(id, _) = self.graph.syntax(owner) else {
                    continue;
                };
                if group != path_start + 1
                    || !matches!(
                        file.arena.items.records[id.0 as usize].kind,
                        ItemKind::Struct(..) | ItemKind::Enum(..)
                    )
                {
                    continue;
                }
                let mut names = file.arena.forest.group_contents(group).peekable();
                while let Some((_, name)) = names.next() {
                    let spelling = file.source.spelling(name.span);
                    if names
                        .peek()
                        .is_none_or(|(_, token)| file.source.spelling(token.span) == ",")
                    {
                        if matches!(spelling, "Eq" | "r#Eq") {
                            self.install_comparison(site, Eq);
                            return;
                        }
                        if matches!(spelling, "PartialEq" | "r#PartialEq") {
                            derive.get_or_insert(site);
                        }
                    }
                    while names
                        .next()
                        .is_some_and(|(_, token)| file.source.spelling(token.span) != ",")
                    {
                    }
                }
            }
        }
        if let Some(site) = derive {
            self.install_comparison(site, PartialEq);
        }
    }

    // Build one header at a time. Creating synthetic items also needs the
    // resolver, so lend the entire header to the operation and put it back
    // before the next lookup.
    fn with_comparison(
        &mut self,
        source: Site,
        update: impl FnOnce(&mut Self, &mut ComparisonHeader),
    ) -> ScopeId {
        let mut header = self.graph.comparison.take().unwrap_or_else(|| {
            let library = self.init_library();
            let scope = self.synthetic_scope();
            self.synthetic(library, Namespace::Type, Kind::Module, "cmp", Some(scope));
            Box::new(ComparisonHeader {
                scope,
                source,
                explicit: false,
                ordering: None,
                option: None,
                declarations: [None; 4],
                methods: [None; 11],
            })
        });
        update(self, &mut header);
        let scope = header.scope;
        self.graph.comparison = Some(header);
        scope
    }

    pub(super) fn comparison_module(&mut self, source: Site) -> ScopeId {
        self.with_comparison(source, |_, _| {})
    }

    pub(in crate::names) fn demand_comparison(&mut self, source: Site, kind: ComparisonTrait) {
        if !self.graph.has_source_sysroot() {
            self.with_comparison(source, |this, header| {
                this.publish_comparison(header, kind);
                header.explicit = true;
            });
        }
    }

    pub(super) fn install_comparison(&mut self, source: Site, kind: ComparisonTrait) {
        self.with_comparison(source, |this, header| this.publish_comparison(header, kind));
    }

    fn publish_comparison(&mut self, header: &mut ComparisonHeader, kind: ComparisonTrait) {
        self.publish_comparison_trait(header, PartialEq);
        if kind == Ord || kind == Eq {
            self.publish_comparison_trait(header, Eq);
        }
        if matches!(kind, Ord | PartialOrd) {
            self.publish_ordering(header);
        }
    }

    pub(super) fn comparison_member(&mut self, key: Key) {
        let Some(header) = self.graph.comparison.as_ref() else {
            return;
        };
        if key.scope != header.scope || key.namespace != Namespace::Type {
            return;
        }
        let word = self.graph.names.get(key.name);
        if word == "Ordering" {
            self.demand_ordering(header.source);
        } else if let Some(kind) = ComparisonTrait::named(word) {
            self.demand_comparison(header.source, kind);
        }
    }

    pub(super) fn demand_ordering(&mut self, source: Site) {
        self.with_comparison(source, |this, header| {
            this.publish_ordering(header);
            header.explicit = true;
        });
    }

    fn publish_ordering(&mut self, header: &mut ComparisonHeader) {
        if header.ordering.is_some() {
            return;
        }
        header.ordering = Some(self.ordering_header(header.scope));
        self.publish_comparison_trait(header, PartialEq);
        self.publish_comparison_trait(header, Eq);
        let library = self.init_library();
        header.option = Some(self.option_header(library));
        self.publish_comparison_trait(header, PartialOrd);
        self.publish_comparison_trait(header, Ord);
    }

    fn publish_comparison_trait(&mut self, header: &mut ComparisonHeader, kind: ComparisonTrait) {
        if header.declaration(kind).is_some() {
            return;
        }
        let binary = matches!(kind, PartialEq | PartialOrd);
        let builtin = self.trait_header(header.scope, kind.name());
        let rhs = binary.then(|| self.rhs_parameter(&builtin));
        for &method in kind.methods() {
            let def = self.synthetic(
                builtin.members,
                Namespace::Value,
                Kind::Function,
                method.name(),
                None,
            );
            header.methods[method as usize] = Some((def, self.prelude_declaration_number(def)));
        }
        header.declarations[kind as usize] = Some(ComparisonDeclaration {
            definition: builtin.definition,
            subject: builtin.subject,
            rhs,
        });
    }
}
