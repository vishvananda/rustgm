use super::{Checker, DefId, HashMap, HashSet, NameId, Site, Syntax};
use crate::names::Kind;
use crate::syntax::items::ItemKind;

#[derive(Default)]
pub(super) struct MethodResultNames {
    pub(super) names: HashSet<NameId>,
    items: Vec<Site>,
    work: Vec<Site>,
    aliases: HashSet<DefId>,
    defaults: HashMap<DefId, Box<[NameId]>>,
}

impl MethodResultNames {
    pub(super) fn collect(
        &mut self,
        checker: &Checker<'_>,
        owner: DefId,
        inherited: Option<DefId>,
    ) {
        if let Some(trait_def) = inherited
            && !self.defaults.contains_key(&trait_def)
        {
            self.collect_names(checker, trait_def, true);
            self.defaults
                .insert(trait_def, self.names.iter().copied().collect());
        }
        self.collect_names(checker, owner, false);
        if let Some(trait_def) = inherited {
            // The impl can use a default without containing a method item.
            self.names.extend(self.defaults[&trait_def].iter().copied());
        }
    }

    fn collect_names(&mut self, checker: &Checker<'_>, owner: DefId, defaults_only: bool) {
        self.names.clear();
        self.aliases.clear();
        let Some(owner) = checker.graph.def(owner).site else {
            return;
        };
        let items = match checker.item(owner).kind {
            ItemKind::Trait { items, .. } | ItemKind::Impl { items, .. } => items,
            _ => unreachable!(),
        };
        self.items.extend(checker.children(owner, items));
        while let Some(method) = self.items.pop() {
            let Some(method) = checker.graph.unwrapped(method) else {
                continue;
            };
            if let Syntax::Expansion(items, tail) = checker.syntax(method) {
                self.items.extend(checker.children(method, items));
                self.items.extend(tail.map(|tail| method.child(tail)));
                continue;
            }
            let Syntax::Item(..) = checker.syntax(method) else {
                continue;
            };
            let item = checker.item(method);
            if let ItemKind::Function {
                parameters,
                result,
                body,
                ..
            } = item.kind
                && (!defaults_only || body.is_some())
            {
                self.work.extend(checker.children(method, parameters));
                self.work.extend(result.map(|result| method.child(result)));
                self.work.extend(checker.children(method, item.generics));
                self.work
                    .extend(checker.children(method, item.where_clause));
            }
        }
        while let Some(site) = self.work.pop() {
            self.visit(checker, site);
        }
    }

    fn visit(&mut self, checker: &Checker<'_>, site: Site) {
        let Some(site) = checker.graph.unwrapped(site) else {
            return;
        };
        let file = checker.graph.modules.file(site.file);
        match checker.syntax(site) {
            Syntax::Qualified(subject, trait_path, member) => {
                let member = site.child(member);
                if matches!(checker.syntax(member), Syntax::Name) {
                    self.names.insert(file.name(member.node));
                }
                self.work.push(site.child(subject));
                self.work.extend(trait_path.map(|path| site.child(path)));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Applied(..) => {
                if checker.associated_types.contains_key(&site) {
                    if let Syntax::Path(_, segments) = checker.syntax(site)
                        && let Some(member) = checker.children(site, segments).next_back()
                        && matches!(checker.syntax(member), Syntax::Name)
                    {
                        self.names.insert(file.name(member.node));
                    }
                } else if let Some(def) = checker.resolved_type(site)
                    && checker.graph.def(def).kind == Kind::Alias
                    && self.aliases.insert(def)
                    && let Some(source) = checker.graph.def(def).site
                {
                    match checker.item(source).kind {
                        ItemKind::TypeAlias(_, Some(ty)) => self.work.push(source.child(ty)),
                        ItemKind::TypeAlias(_, None) => {
                            self.names.insert(checker.graph.def(def).name);
                        }
                        _ => {}
                    }
                }
                match checker.syntax(site) {
                    Syntax::Path(_, segments) => {
                        self.work
                            .extend(checker.children(site, segments).filter(|&segment| {
                                matches!(checker.syntax(segment), Syntax::Applied(..))
                            }));
                    }
                    Syntax::Applied(_, args, result, _) => {
                        self.work.extend(checker.children(site, args));
                        self.work.extend(result.map(|result| site.child(result)));
                    }
                    _ => {}
                }
            }
            Syntax::Parameter(_, Some(ty)) | Syntax::Group(ty) | Syntax::Expansion(_, Some(ty)) => {
                self.work.push(site.child(ty));
            }
            Syntax::Type(_, children) | Syntax::TraitType(_, children) => {
                self.work.extend(checker.children(site, children));
            }
            Syntax::Where(_, subject, bounds) => {
                self.work.push(site.child(subject));
                self.work.extend(checker.children(site, bounds));
            }
            Syntax::Bound(_, _, ty, _) => self.work.push(site.child(ty)),
            Syntax::Constraint(member, value, bounds) => {
                self.work.extend(value.map(|value| site.child(value)));
                self.work.extend(checker.children(site, bounds));
                match checker.syntax(site.child(member)) {
                    Syntax::Applied(_, args, ..) => {
                        self.work.extend(checker.children(site.child(member), args));
                    }
                    Syntax::Path(_, parts) => {
                        for part in checker.children(site.child(member), parts) {
                            if let Syntax::Applied(_, args, ..) = checker.syntax(part) {
                                self.work.extend(checker.children(part, args));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Syntax::Generic(id) => {
                let generic = &file.arena.items.generics[id as usize];
                self.work.extend(generic.ty.map(|ty| site.child(ty)));
                self.work.extend(generic.default.map(|ty| site.child(ty)));
                self.work.extend(checker.children(site, generic.bounds));
            }
            Syntax::FunctionType(id) => {
                let signature = &file.arena.items.function_types[id as usize];
                self.work.extend(signature.result.map(|ty| site.child(ty)));
                self.work
                    .extend(
                        checker
                            .children(site, signature.parameters)
                            .filter_map(|param| {
                                let param = checker.graph.unwrapped(param)?;
                                let (_, _, ty) = checker.syntax(param).field()?;
                                Some(param.child(ty))
                            }),
                    );
            }
            _ => {}
        }
    }
}
