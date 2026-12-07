//! Executable adapters and library exports share the same checked demand roots.
use crate::{resolve::model::DefId, sema::model::Declarations};

#[derive(Clone, Copy)]
pub struct Roots<'a> {
    pub entry: Option<DefId>,
    pub exports: &'a [DefId],
}
impl Roots<'_> {
    #[must_use]
    pub const fn executable(entry: DefId) -> Self {
        Self {
            entry: Some(entry),
            exports: &[],
        }
    }
    pub(crate) fn iter(self) -> impl DoubleEndedIterator<Item = DefId> {
        self.entry.into_iter().chain(self.exports.iter().copied())
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Selected<'a> {
    pub functions: Roots<'a>,
    pub globals: &'a [DefId],
    pub weak_storage: &'a [DefId],
    pub startup: Option<crate::sema::entry::Startup>,
}
pub(super) struct Exports {
    functions: Vec<DefId>,
    globals: Vec<DefId>,
    weak_storage: Vec<DefId>,
}
impl Exports {
    pub(super) fn prepare_unwind_terminators(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
    ) -> Result<(), String> {
        use crate::{
            sema::compiler_items::arithmetic_guards,
            support::{bindings::LangItem, runtime_checks::PanicStrategy},
            types::Kind,
        };
        if facts.panic_strategy != PanicStrategy::Unwind {
            return Ok(());
        }
        for role in [LangItem::PanicCannotUnwind, LangItem::PanicInCleanup] {
            let Some(route) = arithmetic_guards::prepare(report, facts, role)? else {
                continue;
            };
            let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(route.instance.ty())
            else {
                return Err("unwind terminator lost its checked function item".into());
            };
            let definition = DefId(item.0);
            if route.tracked || !facts.stops_unwind(definition) {
                return Err(
                    "source unwind terminator requires an untracked nounwind function".into(),
                );
            }
            if let Err(index) = self.functions.binary_search_by_key(&item.0, |id| id.0) {
                if self.functions.len() >= LIMIT {
                    return Err(EXCEEDED.into());
                }
                self.functions.insert(index, definition);
            }
        }
        Ok(())
    }

    pub fn selected(&self, entry: Option<DefId>) -> Selected<'_> {
        Selected {
            functions: Roots {
                entry,
                exports: &self.functions,
            },
            globals: &self.globals,
            weak_storage: &self.weak_storage,
            startup: None,
        }
    }
}
/// A coarse runaway guard: a whole-graph session exports the roots of every
/// crate in it; this bounds only the sorted root lists.
const LIMIT: usize = 1 << 20;
const EXCEEDED: &str = "export roots exceed their whole-graph runaway limit";

pub(super) fn exports(facts: &Declarations, explicit: &[DefId]) -> Result<Exports, &'static str> {
    if explicit.len() > LIMIT {
        return Err(EXCEEDED);
    }
    let (mut functions, mut globals, weak_storage) = facts.foreign.as_deref().map_or_else(
        || (Vec::new(), Vec::new(), Vec::new()),
        |registry| {
            registry.all_exports(|definition| {
                facts
                    .crates
                    .as_deref()
                    .and_then(|linkage| linkage.rust_symbol(definition))
                    .is_some()
            })
        },
    );
    if let Some(assembly) = facts.assembly_facts.as_deref() {
        use crate::sema::bodies::global_assembly::Operand;
        globals.extend(
            assembly
                .globals
                .iter()
                .flat_map(|assembly| &assembly.operands)
                .filter_map(|operand| match *operand {
                    Operand::Static(id) if facts.initializer_index(id).is_some() => Some(id),
                    _ => None,
                }),
        );
        globals.sort_unstable_by_key(|id| id.0);
        globals.dedup();
    }
    if functions.len().saturating_add(explicit.len()) > LIMIT {
        return Err(EXCEEDED);
    }
    let retained = facts.compiler_retained_statics()?;
    if functions
        .len()
        .saturating_add(explicit.len())
        .saturating_add(globals.len())
        .saturating_add(weak_storage.len())
        .saturating_add(retained.len())
        > LIMIT
    {
        return Err(EXCEEDED);
    }
    functions.extend_from_slice(explicit);
    functions.sort_unstable_by_key(|id| id.0);
    functions.dedup();
    if !retained.is_empty() {
        globals
            .try_reserve(retained.len())
            .map_err(|_| "retained static roots allocation failed")?;
        globals.extend_from_slice(retained);
        globals.sort_unstable_by_key(|id| id.0);
        globals.dedup();
    }
    Ok(Exports {
        functions,
        globals,
        weak_storage,
    })
}
