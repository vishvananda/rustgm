use super::{DefId, ExpansionError, FileId, Graph, HashMap, HashSet, Kind, Site, Target};
use crate::syntax::{NodeId, Syntax, configuration::NameAttribute};

#[derive(Default)]
pub(in crate::names) struct LegacyArguments {
    pub(in crate::names) positions: HashMap<DefId, Box<[u32]>>,
    pub(in crate::names) operands: HashMap<Site, Box<[NodeId]>>,
}

impl Graph {
    pub(in crate::names) fn prepare_legacy_calls(
        &mut self,
    ) -> std::result::Result<(), ExpansionError> {
        let mut attributes = HashMap::default();
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(node, attribute) in &file.configuration.name_attributes {
                if let NameAttribute::LegacyConstGenerics(group) = attribute
                    && let Some(node) = file.unwrap(node)
                {
                    attributes.insert(
                        Site {
                            file: FileId::new(index),
                            node,
                        },
                        group,
                    );
                }
            }
        }
        if !attributes.is_empty() {
            for (index, def) in self.definitions.locals() {
                let Some(site) = def.site else { continue };
                let Some(&group) = attributes.get(&site) else {
                    continue;
                };
                let Some(group) = group else {
                    return Err(self
                        .type_diagnostic(site, "legacy const arguments require a position list"));
                };
                if def.kind != Kind::Function {
                    return Err(
                        self.type_diagnostic(site, "legacy const positions require a function")
                    );
                }
                let file = self.modules.file(site.file);
                let forest = &file.arena.forest.nodes;
                let mut positions = Vec::new();
                let mut expect_position = true;
                for tree in
                    &forest[group as usize + 1..forest[group as usize].after(group) as usize]
                {
                    let spelling = file.source.spelling(tree.span);
                    if expect_position {
                        let position = spelling.parse::<u32>().map_err(|_| {
                            self.type_diagnostic(site, "invalid legacy const argument position")
                        })?;
                        positions.push(position);
                    } else if spelling != "," {
                        return Err(self
                            .type_diagnostic(site, "invalid legacy const argument position list"));
                    }
                    expect_position = !expect_position;
                }
                if positions.is_empty()
                    || positions.iter().copied().collect::<HashSet<_>>().len() != positions.len()
                {
                    return Err(self.type_diagnostic(
                        site,
                        "legacy const positions must be nonempty and distinct",
                    ));
                }
                self.legacy_metadata
                    .get_or_insert_with(Box::default)
                    .positions
                    .insert(DefId::new(index), positions.into_boxed_slice());
            }
        }
        self.partition_legacy_calls()
    }

    fn partition_legacy_calls(&mut self) -> std::result::Result<(), ExpansionError> {
        let Some(legacy) = &self.legacy_metadata else {
            return Ok(());
        };
        let references: HashMap<_, _> = self
            .references
            .iter()
            .filter_map(|reference| {
                let (Target::Def(def) | Target::Associated(def)) = reference.target else {
                    return None;
                };
                legacy
                    .positions
                    .get(&def)
                    .map(|positions| (reference.site, positions.as_ref()))
            })
            .collect();
        if references.is_empty() {
            return Ok(());
        }
        let mut calls = Vec::new();
        for (index, file) in self.modules.files.iter().enumerate() {
            let file_id = FileId::new(index);
            let arena = &file.arena;
            for index in 0..arena.len() {
                let node = NodeId::new(index);
                let Syntax::Call(callee, args) = arena.node(node).kind else {
                    continue;
                };
                if !file.configuration.is_active(node) {
                    continue;
                }
                let mut path = callee;
                while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
                    arena.node(path).kind
                {
                    path = inner;
                }
                let site = Site {
                    file: file_id,
                    node: path,
                };
                let Some(&positions) = references.get(&site) else {
                    continue;
                };
                let last = match arena.node(path).kind {
                    Syntax::Path(_, segments) => arena.children(segments).next_back(),
                    _ => Some(path),
                };
                if last.is_some_and(|last| matches!(arena.node(last).kind, Syntax::Applied(..))) {
                    continue;
                }
                let mut arguments: Vec<_> = arena
                    .children(args)
                    .filter(|&arg| file.configuration.is_active(arg))
                    .map(Some)
                    .collect();
                let mut consts = Vec::with_capacity(positions.len());
                for &position in positions {
                    let argument = arguments
                        .get_mut(position as usize)
                        .and_then(Option::take)
                        .ok_or_else(|| {
                            self.type_diagnostic(
                                Site { node, ..site },
                                "missing legacy const argument operand",
                            )
                        })?;
                    consts.push(argument);
                }
                calls.push((
                    site,
                    node,
                    callee,
                    consts,
                    arguments.into_iter().flatten().collect::<Vec<_>>(),
                ));
            }
        }
        for (site, call, callee, consts, runtime) in calls {
            self.legacy_metadata
                .as_mut()
                .ok_or(crate::source::Missing("legacy argument metadata"))?
                .operands
                .insert(site, consts.into_boxed_slice());
            self.modules.files[site.file.index()]
                .arena
                .replace_call_arguments(call, callee, &runtime);
        }
        Ok(())
    }
}
