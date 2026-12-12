//! Capture requirements consume typed places and the actual expression use context.
mod matched;
mod nested;
mod receivers;
use super::{Checker, Domain, Error, Kind, NodeId, TermId, places::Places};
use crate::support::hash::{HashMap, HashSet};
use crate::{
    resolve::{model::DefId, unit::NodeKey},
    sema::{
        closures::captures::{Mode, PathId, Plan},
        closures::{AccessKind, AdjustedAccess},
        scalar,
    },
    support::call_traits::CallTrait,
    syntax::ast::{BlockFlavor, List, Unary},
    types::{closure::CallKind, infer},
};
pub(in crate::sema::bodies) use nested::{Formation, children};

pub(in crate::sema::bodies) struct Captures {
    pub plan: Plan,
    pub types: Vec<TermId>,
    pub accesses: HashMap<NodeKey, PathId>,
    pub adjusted_accesses: HashMap<(NodeKey, AccessKind), AdjustedAccess>,
    pub mentions: Vec<PathId>,
    pub nested_accesses: HashMap<(NodeKey, PathId), PathId>,
    pub kind: CallKind,
    pub owned_reborrow: bool,
    pub work: usize,
}
#[derive(Clone, Copy)]
enum Use {
    Value,
    ValueOf(TermId),
    Shared,
    Mutable,
    Mention,
}
struct Work {
    node: NodeId,
    usage: Use,
    dereferences: u32,
    receiver: Option<(NodeId, AccessKind)>,
}
struct Collector<'a> {
    children: HashMap<NodeId, Option<Formation<'a>>>,
    nested_accesses: HashMap<(NodeKey, PathId), PathId>,
    places: Places,
    mentions: Vec<PathId>,
    mentioned: HashSet<PathId>,
    pending: Vec<Work>,
    calls: HashMap<NodeId, (Option<CallTrait>, u32)>,
    methods: HashMap<NodeId, (u32, Option<TermId>)>,
    comparisons: HashSet<NodeId>,
    references: HashMap<NodeId, receivers::ReferenceUse>,
    adjusted: HashSet<NodeId>,
    adjusted_accesses: HashMap<(NodeKey, AccessKind), AdjustedAccess>,
    kind: CallKind,
    owned_reborrow: bool,
    moving: bool,
    resumable: Option<NodeId>,
    work: usize,
}
impl Checker<'_> {
    pub(in crate::sema::bodies) fn capture_uses(
        &mut self,
        source: NodeId,
        root: NodeId,
        bindings: &[(DefId, TermId)],
        children: HashMap<NodeId, Option<Formation<'_>>>,
    ) -> Result<Captures, Error> {
        let (moving, resumable) = match self.kind(source) {
            Kind::Closure { moving, .. } => (moving, None),
            Kind::Block {
                flavor: BlockFlavor::AsyncMove | BlockFlavor::GenMove,
                ..
            } => (true, Some(source)),
            _ => return Err(self.error(source, "missing body capture owner")),
        };
        let reference_uses = receivers::reference_uses(self, source)?;
        let mut collector = Collector {
            children,
            nested_accesses: HashMap::default(),
            places: Places::new(bindings),
            mentions: Vec::new(),
            mentioned: HashSet::default(),
            pending: Vec::new(),
            calls: self
                .state
                .call_types
                .invocations
                .iter()
                .map(|(node, pending)| (*node, pending.capture_receiver()))
                .collect(),
            methods: self
                .state
                .call_types
                .methods
                .iter()
                .enumerate()
                .filter(|(index, (node, _))| !self.access_step_method(*node, *index))
                .map(|(_, value)| value)
                .map(|(node, pending)| (*node, pending.capture_receiver()))
                .collect(),
            comparisons: self
                .state
                .call_types
                .methods
                .iter()
                .enumerate()
                .filter(|(index, (node, _))| !self.access_step_method(*node, *index))
                .map(|(_, value)| value)
                .filter_map(|(node, pending)| {
                    crate::sema::compiler_items::comparison_member(
                        self.report,
                        self.facts,
                        pending.method(),
                    )
                    .map(|_| *node)
                })
                .collect(),
            references: reference_uses.references,
            adjusted: reference_uses.adjusted,
            adjusted_accesses: HashMap::default(),
            kind: CallKind::Shared,
            owned_reborrow: false,
            moving,
            resumable,
            work: 0,
        };
        // The closure introducer's own edition selects its capture precision.
        if self.introducer_edition(source)?.legacy().is_some() {
            collector.places.graph.capture_whole_variables();
        }
        collector.push(root, Use::Value);
        while let Some(work) = collector.pending.pop() {
            collector.work += 1;
            if collector.work > 1_000_000 {
                return Err(self.error(work.node, "closure use work limit exceeded"));
            }
            if self.active(work.node) {
                collector.visit(self, &work)?;
            }
        }
        let work = collector.work + collector.places.work();
        Ok(Captures {
            plan: collector
                .places
                .graph
                .finish()
                .map_err(|e| self.error(source, e))?,
            types: collector.places.types,
            accesses: collector.places.accesses,
            adjusted_accesses: collector.adjusted_accesses,
            mentions: collector.mentions,
            nested_accesses: collector.nested_accesses,
            kind: collector.kind,
            owned_reborrow: collector.owned_reborrow,
            work,
        })
    }
    fn capture_copy(&mut self, node: NodeId, term: TermId) -> Result<bool, Error> {
        match self
            .state
            .infer
            .unresolved_domain(term)
            .map_err(|e| self.error(node, e))?
        {
            Some(Domain::Integer | Domain::Float) => return Ok(true),
            Some(Domain::Any) => {
                return Err(self.error(
                    node,
                    "capture Copy permission requires a determined input type",
                ));
            }
            None => {}
        }
        // Pointer and reference Copy rules depend on their outer type.
        match self.head(node, term)? {
            Some(infer::Constructor::Pointer { .. }) => return Ok(true),
            Some(infer::Constructor::Reference { mutable, .. }) => return Ok(!mutable),
            _ => {}
        }
        let ty = self
            .state
            .infer
            .resolved(&mut self.facts.types, term)
            .map_err(|e| {
                self.error(
                    node,
                    match e {
                        infer::Error::Unresolved => {
                            "capture Copy permission requires a determined input type".to_owned()
                        }
                        _ => e.to_string(),
                    },
                )
            })?;
        if self.facts.generics.has_nominal_requirements {
            self.prepare_storage(node, ty)?;
        }
        let derived = self
            .state
            .parameter_copies
            .as_mut()
            .unwrap_or(&mut self.facts.copies)
            .demand(
                &self.facts.types,
                &self.facts.aggregates,
                &self.facts.derives,
                ty,
            )
            .map(|properties| properties.copy)
            .map_err(|e| self.error(node, e))?;
        if derived || self.facts.source_bindings.is_none() {
            return Ok(derived);
        }
        self.source_copy_probe(node, term)
    }
}
impl Collector<'_> {
    fn push(&mut self, node: NodeId, usage: Use) {
        self.pending.push(Work {
            node,
            usage,
            dereferences: 0,
            receiver: None,
        });
    }
    fn list(&mut self, checker: &Checker<'_>, list: List) {
        for &node in checker
            .report
            .package
            .unit(checker.state.file)
            .configured
            .ast
            .list(list)
            .iter()
            .rev()
        {
            self.push(node, Use::Value);
        }
    }
    fn remember_adjusted(
        &mut self,
        checker: &Checker<'_>,
        site: NodeId,
        kind: AccessKind,
        path: PathId,
        dereferences: u32,
    ) -> Result<(), Error> {
        let access = AdjustedAccess { path, dereferences };
        if self
            .adjusted_accesses
            .insert((checker.key(site), kind), access)
            .is_some_and(|prior| prior != access)
        {
            return Err(checker.error(site, "capture input selection changed"));
        }
        Ok(())
    }

    fn use_place(&mut self, checker: &mut Checker<'_>, work: &Work) -> Result<bool, Error> {
        let Some(mut place) = self.places.get(checker, work.node)? else {
            return Ok(false);
        };
        let converted;
        let work = if self.adjusted.contains(&work.node) {
            converted = self.reference_use(checker, work)?;
            &converted
        } else {
            work
        };
        for _ in 0..work.dereferences {
            place = self.places.dereference(checker, work.node, place)?;
        }
        if work.dereferences != 0
            && let Some((site, kind)) = work.receiver
        {
            self.remember_adjusted(checker, site, kind, place.path, work.dereferences)?;
            self.owned_reborrow |= self.moving
                && kind == AccessKind::Reference
                && matches!(work.usage, Use::Mutable)
                && !place.raw;
        }
        if matches!(work.usage, Use::Mention) {
            if self.mentioned.insert(place.path) {
                self.mentions.push(place.path);
            }
            if self.places.graph.captures_whole_variables() {
                // Before 2021 a wildcard still captures its mentioned variable.
                let mode = if self.moving {
                    Mode::Value
                } else {
                    Mode::Shared
                };
                self.places
                    .graph
                    .require(place.capture_path(self.moving, false), mode)
                    .map_err(|e| checker.error(work.node, e))?;
            }
            return Ok(true);
        }
        let term = match work.usage {
            Use::ValueOf(leaf) => leaf,
            _ => self.places.types[place.path.index()],
        };
        let mut mode = if place.raw {
            Mode::Shared
        } else {
            match work.usage {
                Use::Shared => Mode::Shared,
                Use::Mutable => {
                    self.kind = self.kind.max(CallKind::Mutable);
                    Mode::Mutable
                }
                Use::Value | Use::ValueOf(_) if checker.capture_copy(work.node, term)? => {
                    Mode::Shared
                }
                Use::Value | Use::ValueOf(_) => {
                    self.kind = CallKind::Once;
                    Mode::Value
                }
                Use::Mention => return Err(checker.error(work.node, "unexpected capture mention")),
            }
        };
        let path = place.capture_path(self.moving, mode == Mode::Value);
        if self.moving {
            mode = Mode::Value;
        }
        self.places
            .graph
            .require(path, mode)
            .map_err(|e| checker.error(work.node, e))?;
        Ok(true)
    }
    #[expect(
        clippy::too_many_lines,
        reason = "typed expression-use dispatch keeps capture contexts explicit without recursive traversal"
    )]
    fn visit(&mut self, checker: &mut Checker<'_>, work: &Work) -> Result<(), Error> {
        if self.use_place(checker, work)? {
            return Ok(());
        }
        let node = work.node;
        match checker.kind(node) {
            Kind::Group(value)
            | Kind::Attributed { value, .. }
            | Kind::ConstClosure { closure: value, .. }
            | Kind::Label { value, .. }
            | Kind::Statement { value, .. } => self.push(value, work.usage),
            Kind::Name(..)
            | Kind::Path { .. }
            | Kind::Qualified { .. }
            | Kind::Literal(_)
            | Kind::Item(_)
            | Kind::EmptyStatement
            | Kind::Continue(_)
            | Kind::Block {
                flavor: crate::syntax::ast::BlockFlavor::Const,
                ..
            } => {}
            Kind::Block {
                flavor:
                    BlockFlavor::Async
                    | BlockFlavor::AsyncMove
                    | BlockFlavor::Gen
                    | BlockFlavor::GenMove,
                ..
            } if self.resumable != Some(node) => self.nested(checker, node)?,
            Kind::Block {
                statements, tail, ..
            }
            | Kind::Expansion {
                children: statements,
                tail,
            } => {
                if let Some(tail) = tail {
                    self.push(tail, work.usage);
                }
                self.list(checker, statements);
            }
            Kind::Unary { op, operand } => self.push(
                operand,
                match op {
                    Unary::Borrow | Unary::RawConst => Use::Shared,
                    Unary::BorrowMut | Unary::RawMut => Use::Mutable,
                    // A selected `Deref`/`DerefMut` call borrows its operand.
                    Unary::Dereference => match checker.language_dereference(node) {
                        Some(false) => Use::Shared,
                        Some(true) => Use::Mutable,
                        None => Use::Value,
                    },
                    _ => Use::Value,
                },
            ),
            Kind::Binary { op, left, right } => {
                if self.comparisons.contains(&node) {
                    self.push(right, Use::Shared);
                    self.push(left, Use::Shared);
                    return Ok(());
                }
                self.push(right, Use::Value);
                if op == crate::lex::token::Punctuation::Equal && checker.destructures(left) {
                    // Only place leaves are written; `_` mentions nothing.
                    for entry in checker.assignee_walk(left).iter().rev() {
                        if entry.role == crate::syntax::assignee::Role::Place {
                            self.push(entry.node, Use::Mutable);
                        }
                    }
                    return Ok(());
                }
                self.push(
                    left,
                    if op == crate::lex::token::Punctuation::Equal
                        || scalar::compound_operator(op).is_some()
                    {
                        Use::Mutable
                    } else {
                        Use::Value
                    },
                );
            }
            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => {
                if let Some(otherwise) = otherwise {
                    self.push(otherwise, Use::Value);
                }
                if let Some(value) = value {
                    self.let_value(checker, pattern, value)?;
                }
            }
            Kind::Call { callee, arguments } => {
                self.list(checker, arguments);
                self.call(checker, node, callee)?;
            }
            Kind::Tuple(elements) | Kind::Array(elements) => self.list(checker, elements),
            Kind::MethodCall {
                receiver,
                arguments,
                ..
            }
            | Kind::GenericMethodCall {
                receiver,
                arguments,
                ..
            } => {
                self.list(checker, arguments);
                self.method(checker, node, receiver)?;
            }
            Kind::Index { value, index } => self.index(checker, work, value, index)?,
            Kind::Field { value, .. } => self.field(checker, node, value, work.usage)?,
            Kind::Repeat { value, .. }
            | Kind::Cast { value, .. }
            | Kind::FieldInit { value, .. } => self.push(value, Use::Value),
            Kind::Struct { fields, base, .. } => {
                if let Some(base) = base {
                    self.push(base, Use::Value);
                }
                self.list(checker, fields);
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                if let Some(otherwise) = otherwise {
                    self.push(otherwise, Use::Value);
                }
                self.push(then, Use::Value);
                self.push(condition, Use::Value);
            }
            Kind::Match { value, .. } => {
                let id = *checker
                    .facts
                    .patterns
                    .matches
                    .get(&checker.key(node))
                    .ok_or_else(|| checker.error(node, "missing capture match selection"))?;
                let decision = &checker.facts.patterns.decisions[id as usize];
                let mut roots = Vec::new();
                for index in (decision.start..decision.end).rev() {
                    let arm = checker.facts.patterns.arms[index as usize];
                    self.push(arm.value.node, Use::Value);
                    if let Some(guard) = arm.guard {
                        self.push(guard.node, Use::Value);
                    }
                    roots.extend(arm.pattern);
                }
                roots.reverse();
                self.scrutinee(checker, value, &roots)?;
            }
            // A computed `if let`/`while let` scrutinee is consumed like a
            // computed match's; its bindings are local to the closure body.
            Kind::LetCondition { value, .. } => {
                let pattern = checker
                    .facts
                    .patterns
                    .conditions
                    .get(&checker.key(node))
                    .ok_or_else(|| checker.error(node, "missing capture condition pattern"))?
                    .pattern;
                self.scrutinee(checker, value, &[pattern])?;
            }
            Kind::For { iterator, body, .. } => {
                // IntoIterator consumes the expression. The iteration pattern binds only locals.
                self.push(body, Use::Value);
                self.push(iterator, Use::Value);
            }
            Kind::Loop { body } | Kind::TryBlock { body, .. } => self.push(body, Use::Value),
            Kind::While { condition, body } => {
                self.push(body, Use::Value);
                self.push(condition, Use::Value);
            }
            Kind::Return(value)
            | Kind::Yield(value)
            | Kind::Break { value, .. }
            | Kind::LibraryValue { value, .. } => {
                if let Some(value) = value {
                    self.push(value, Use::Value);
                }
            }
            Kind::Range { start, end, .. } => {
                if let Some(end) = end {
                    self.push(end, Use::Value);
                }
                if let Some(start) = start {
                    self.push(start, Use::Value);
                }
            }
            Kind::Closure { .. } => self.nested(checker, node)?,
            _ => return Err(checker.error(node, "this typed capture use is not implemented")),
        }
        Ok(())
    }
    /// A computed scrutinee is consumed and its bindings are local; a captured
    /// place is used as its patterns require.
    fn scrutinee(
        &mut self,
        checker: &mut Checker<'_>,
        value: NodeId,
        roots: &[crate::sema::patterns::PatternId],
    ) -> Result<(), Error> {
        if let Some(place) = self.places.get(checker, value)? {
            self.pattern_uses(checker, value, place, roots)
        } else {
            self.push(value, Use::Value);
            Ok(())
        }
    }
    fn let_value(
        &mut self,
        checker: &mut Checker<'_>,
        pattern: NodeId,
        value: NodeId,
    ) -> Result<(), Error> {
        if let Some(&root) = checker.facts.patterns.roots.get(&checker.key(pattern)) {
            return self.scrutinee(checker, value, &[root]);
        }
        let mut simple = pattern;
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } = checker.kind(simple)
        {
            simple = inner;
        }
        let usage = match checker.kind(simple) {
            Kind::Wildcard => Use::Mention,
            Kind::Binding {
                by_ref: false,
                subpattern: None,
                ..
            } => Use::Value,
            _ => return Err(checker.error(pattern, "missing capture pattern selection")),
        };
        self.push(value, usage);
        Ok(())
    }
}
