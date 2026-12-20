mod semantics;

use std::fmt::{self, Display};
use std::io::{self, BufWriter, Write};

use crate::names::Kind;
use crate::token_output::write_spelling;

use super::declarations::generics::{Argument, ConstArgument};
use super::store::{Abi, List, ObjectBound, Shape, TypeId, array_length};
use super::{
    Adjustment, AggregateOp, BinaryOp, Checker, DefId, DerefStep, FileId, Function, Graph, HashMap,
    Initializer, InitializerKind, Namespace, NodeId, NodeLink, Operation, ReborrowKind, Region,
    RegionCoercion, RegionFact, RegionOrigin, Scalar, ScalarKind, SemanticView, Site, Syntax,
    TypedCrate, Types, site_key, store,
};

impl Display for Site {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}:{}", self.file, self.node)
    }
}

impl TypedCrate {
    pub(crate) fn write(&self, graph: &Graph, foreign: bool, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(out, "typed-crate 1")?;
        let definitions_order = (!self.generic_parameters.is_empty())
            .then(|| {
                semantics::DefinitionOrder::new(
                    graph,
                    &self.generic_parameters,
                    SemanticView::Crate,
                )
            })
            .transpose()?;
        let number = |def: DefId| {
            definitions_order
                .as_ref()
                .map_or(def.index(), |order| order.number(def))
        };
        self.types.write_type_table(
            &mut out,
            &self.generic_parameters,
            None,
            Some(graph),
            |def| super::store::declaration_number(def, &self.generic_parameters),
        )?;
        let definitions =
            self.write_definitions(graph, &mut out, definitions_order.as_ref(), true)?;
        let functions = self.write_functions(
            graph,
            foreign || graph.requests_feature("repr_simd"),
            &mut out,
            number,
        )?;
        for &Initializer {
            def,
            source,
            ty,
            value,
            kind,
            ..
        } in &self.initializers
        {
            let kind = match kind {
                InitializerKind::Const => "const",
                InitializerKind::Static => "static",
                InitializerKind::StaticMut => "static-mut",
            };
            writeln!(
                out,
                "initializer {kind} def={} type={ty} source={source} value={value}",
                number(def)
            )?;
        }
        if !graph.source_provider() {
            for fact in &self.regions {
                fact.write(&mut out)?;
            }
        }
        for &(parameter, binding, def, ty, mutable) in &self.inspected_receivers {
            writeln!(
                out,
                "receiver parameter={parameter} binding={binding} def={} type={ty} mutable={mutable}",
                number(def)
            )?;
        }
        if graph.source_provider() {
            self.write_source_regions(&mut out)?;
        }
        let mut scalars = self.scalars.iter().peekable();
        let mut operations = self.operations.iter().peekable();
        let mut adjustments = self.adjustments.iter().peekable();
        let mut links = self.links.iter().peekable();
        let has_simd = self
            .aggregates
            .nominals
            .iter()
            .any(|nominal| nominal.repr.simd);
        for (file, facts) in self.facts.iter().enumerate() {
            let file = FileId::new(file);
            for (node, &ty) in facts.iter().enumerate() {
                let Some(ty) = ty else { continue };
                let site = Site {
                    file,
                    node: NodeId::new(node),
                };
                let span = graph.modules.file(site.file).span(site.node);
                write!(
                    out,
                    "node {site} type={ty} span={}:{}",
                    span.start, span.end
                )?;
                while let Some(&(_, link)) = links.next_if(|record| record.0 == site) {
                    match link {
                        NodeLink::Binding(binding) | NodeLink::Data(binding)
                            if graph.def(binding).site == Some(site) =>
                        {
                            write!(out, " binding={}", number(binding))?;
                        }
                        NodeLink::Binding(_)
                        | NodeLink::Data(_)
                        | NodeLink::Callable(_)
                        | NodeLink::ClosurePointer(_)
                        | NodeLink::BoundCallable(_)
                        | NodeLink::Closure(_)
                        | NodeLink::Direct(_)
                        | NodeLink::ObjectConversion(_)
                        | NodeLink::InlineConstant(_)
                        | NodeLink::ImportedConstant(..) => {}
                        NodeLink::Control(target) => {
                            write!(out, " control={}", site.child(target))?;
                        }
                    }
                }
                writeln!(out)?;
                if let Some(scalar) = scalars.next_if(|record| record.site == site) {
                    scalar.write(&mut out)?;
                }
                if let Some(&(_, operation)) = operations.next_if(|record| record.0 == site) {
                    let operation = if graph.source_provider()
                        && let Operation::DerefCall(step) = operation
                        && let DerefStep::Trait { signature, .. } = self.deref_steps[step as usize]
                    {
                        Operation::Call(signature)
                    } else {
                        operation
                    };
                    if let Operation::Aggregate(AggregateOp::Field(field)) = operation
                        && matches!(graph.syntax(site), Syntax::FieldInit(..))
                    {
                        writeln!(out, "operation {site} field-init field={field}")?;
                    } else {
                        operation.write(
                            &mut out,
                            site,
                            graph.source_provider()
                                || has_simd && self.simd_field_operation(operation),
                        )?;
                    }
                } else if has_simd && let Some(length) = self.simd_index_length(graph, site) {
                    writeln!(out, "operation {site} index length={length}")?;
                }
                if let Some(&count) = self.autoderefs.get(&site)
                    && count != 0
                {
                    writeln!(out, "autoderef {site} count={count}")?;
                }
                while let Some(&(_, adjustment, target)) =
                    adjustments.next_if(|record| record.0 == site)
                {
                    let kind = match adjustment {
                        Adjustment::Never => "never",
                        Adjustment::FunctionPointer => "function-pointer",
                        Adjustment::Reborrow(..) => "reborrow",
                        Adjustment::Equality => "equality",
                        Adjustment::RawPointer => "raw-pointer",
                        Adjustment::Dereference => "dereference",
                        Adjustment::DerefCall(_) => "deref-call",
                        Adjustment::Unsize(_) => "unsize",
                    };
                    writeln!(out, "adjustment {site} {kind} target={target}")?;
                    if let Adjustment::Reborrow(borrow, kind) = adjustment {
                        let unsize = matches!(kind, ReborrowKind::Unsize | ReborrowKind::Cast);
                        writeln!(
                            out,
                            "reference-adjustment {site} dereferences=1 unsize={unsize} two-phase=false borrow={borrow}"
                        )?;
                    }
                }
            }
        }
        out.write_all(b"eof ")?;
        self.type_summary(&mut out, definitions, functions)?;
        out.flush()
    }

    pub(crate) fn write_type_counts(
        &self,
        graph: &Graph,
        foreign: bool,
        out: impl Write,
    ) -> io::Result<()> {
        let mut sink = io::sink();
        let order = (!self.generic_parameters.is_empty())
            .then(|| {
                semantics::DefinitionOrder::new(
                    graph,
                    &self.generic_parameters,
                    SemanticView::Crate,
                )
            })
            .transpose()?;
        let definitions = self.write_definitions(graph, &mut sink, order.as_ref(), false)?;
        let foreign = foreign || graph.requests_feature("repr_simd");
        let functions = if graph.source_provider() {
            self.write_source_functions(graph, foreign, &mut sink, DefId::index)?
        } else {
            self.functions.len() + self.imported_functions(graph, foreign).count()
        };
        self.type_summary(out, definitions, functions)
    }

    fn type_summary(
        &self,
        mut out: impl Write,
        definitions: usize,
        functions: usize,
    ) -> io::Result<()> {
        let receivers = self.inspected_receivers.len();
        write!(
            out,
            "types={} definitions={definitions} nodes={} functions={} initializers={}",
            self.types.shapes.len(),
            self.fact_count,
            functions,
            self.initializers.len()
        )?;
        if receivers != 0 || !self.aggregates.destructors.is_empty() {
            write!(
                out,
                " destructors={} receivers={receivers}",
                self.aggregates.destructors.len()
            )?;
        }
        writeln!(out)
    }

    fn simd_field_operation(&self, operation: Operation<TypeId>) -> bool {
        let (Operation::Aggregate(AggregateOp::Field(field))
        | Operation::FieldDeref(AggregateOp::Field(field), ..)) = operation
        else {
            return false;
        };
        let variants = &self.aggregates.variants;
        let variant = variants.partition_point(|variant| variant.fields.end <= field);
        variants
            .get(variant)
            .is_some_and(|variant| self.aggregates.nominals[variant.owner as usize].repr.simd)
    }

    fn simd_index_length(&self, graph: &Graph, site: Site) -> Option<u64> {
        let Syntax::Index(base, _) = graph.syntax(site) else {
            return None;
        };
        let base = site.child(base);
        let row = self
            .operations
            .binary_search_by_key(&site_key(base), |row| site_key(row.0))
            .ok()?;
        if !self.simd_field_operation(self.operations[row].1) {
            return None;
        }
        let Shape::Array(_, length) = self
            .types
            .get(self.facts[base.file.index()][base.node.index()]?)
        else {
            return None;
        };
        Some(array_length(length))
    }

    fn imported_functions<'a>(
        &'a self,
        graph: &'a Graph,
        foreign: bool,
    ) -> impl Iterator<Item = (DefId, Site, TypeId)> + 'a {
        use crate::syntax::items::ItemKind;
        self.definitions
            .iter()
            .enumerate()
            .filter_map(move |(index, &ty)| {
                let Shape::Item(def, signature, ..) = self.types.get(ty?) else {
                    return None;
                };
                let Shape::Function { abi, .. } = self.types.get(signature) else {
                    return None;
                };
                if def.index() != index {
                    return None;
                }
                if let Some(atomic) = &graph.atomic
                    && graph.atomic_op(def).is_some()
                {
                    return Some((def, atomic.source, signature));
                }
                let source = graph.def(def).site?;
                (matches!(
                    graph.item_kind_at(source),
                    Some(ItemKind::Function { body: None, .. })
                ) && (self.traits.method_traits.contains_key(&def) || foreign && abi.uses_sysv()))
                .then_some((def, source, signature))
            })
    }

    fn write_functions(
        &self,
        graph: &Graph,
        foreign: bool,
        out: &mut impl Write,
        number: impl Fn(DefId) -> usize,
    ) -> io::Result<usize> {
        if graph.source_provider() {
            return self.write_source_functions(graph, foreign, out, number);
        }
        let mut imports = self.imported_functions(graph, foreign).peekable();
        let mut count = 0;
        for function in &self.functions {
            while let Some((def, source, signature)) =
                imports.next_if(|entry| entry.0 < function.def)
            {
                writeln!(
                    out,
                    "function def={} source={source} signature={signature} body=-",
                    number(def)
                )?;
                count += 1;
            }
            let Function {
                def,
                source,
                signature,
                body,
                ..
            } = function;
            writeln!(
                out,
                "function def={} source={source} signature={signature} body={body}",
                number(*def)
            )?;
            count += 1;
        }
        for (def, source, signature) in imports {
            writeln!(
                out,
                "function def={} source={source} signature={signature} body=-",
                number(def)
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn write_source_functions(
        &self,
        graph: &Graph,
        foreign: bool,
        out: &mut impl Write,
        number: impl Fn(DefId) -> usize,
    ) -> io::Result<usize> {
        use crate::syntax::items::ItemKind;

        let bodies: HashMap<_, _> = self.functions.iter().map(|f| (f.def, f.body)).collect();
        let mut count = 0;
        for index in 0..self.types.shapes.len() {
            let ty = TypeId::new(index);
            let Shape::Item(def, signature, ..) = self.types.get(ty) else {
                continue;
            };
            if self.definitions.get(def.index()) != Some(&Some(ty)) {
                continue;
            }
            let Some(source) = graph.def(def).site else {
                continue;
            };
            let def_number = number(def);
            if let Some(body) = bodies.get(&def) {
                writeln!(
                    out,
                    "function def={def_number} source={source} signature={signature} body={body}"
                )?;
            } else {
                let Shape::Function { abi, .. } = self.types.get(signature) else {
                    continue;
                };
                if !matches!(
                    graph.item_kind_at(source),
                    Some(ItemKind::Function { body: None, .. })
                ) || !(self.traits.method_traits.contains_key(&def)
                    || foreign && abi.uses_sysv())
                {
                    continue;
                }
                writeln!(
                    out,
                    "function def={def_number} source={source} signature={signature} body=-"
                )?;
            }
            count += 1;
        }
        Ok(count)
    }

    fn write_source_regions(&self, out: &mut impl Write) -> io::Result<()> {
        let variables = self
            .regions
            .iter()
            .filter(|fact| matches!(fact, RegionFact::Variable { .. }));
        let proof = self.regions.iter().filter(|fact| {
            !matches!(
                fact,
                RegionFact::Variable { .. } | RegionFact::Coercion { .. }
            )
        });
        let coercions = self
            .regions
            .iter()
            .filter(|fact| matches!(fact, RegionFact::Coercion { .. }));
        for fact in variables.chain(proof).chain(coercions) {
            fact.write(out)?;
        }
        Ok(())
    }
    fn write_definitions(
        &self,
        graph: &Graph,
        out: &mut impl Write,
        order: Option<&semantics::DefinitionOrder>,
        render: bool,
    ) -> io::Result<usize> {
        let mut definitions = 0;
        let canonical = order
            .into_iter()
            .flat_map(|order| order.definitions(self.definitions.len()));
        let ordinary = (0..order.map_or(self.definitions.len(), |_| 0)).map(DefId::new);
        for def in canonical.chain(ordinary) {
            let binding = graph.def(def);
            if graph.source_provider()
                && binding.namespace == Namespace::Type
                && binding.kind == Kind::Variant
                && let Some(&(_, index)) = self.aggregates.constructors.get(&def)
                && !matches!(
                    self.aggregates.variants[index as usize].form,
                    crate::syntax::items::Shape::Record
                )
            {
                continue;
            }
            if let Some(ty) = self.definitions[def.index()] {
                definitions += 1;
                if !render {
                    continue;
                }
                let index = order.map_or(def.index(), |order| order.number(def));
                Self::write_definition(graph, out, def, ty, index, false)?;
            }
        }
        Ok(definitions)
    }
    fn write_definition(
        graph: &Graph,
        out: &mut impl Write,
        def: DefId,
        ty: TypeId,
        index: usize,
        anonymous_input_name: bool,
    ) -> io::Result<()> {
        let def = graph.def(def);
        write!(out, "def {index} type={ty} name=\"")?;
        if anonymous_input_name
            && def.kind == Kind::Generic
            && let Some(site) = def.site
            && matches!(graph.syntax(site), Syntax::TraitType(true, _))
        {
            write!(out, "#impl-trait-{}-{}", site.file, site.node)?;
        } else {
            write_spelling(out, graph.names.get(def.name).as_bytes())?;
        }
        write!(out, "\"")?;
        if let Some(site) = def.site {
            write!(out, " source={site}")?;
        }
        writeln!(out)
    }
}

impl Types {
    pub(super) fn write_table(
        &self,
        out: &mut impl Write,
        generic_parameters: &[DefId],
    ) -> io::Result<()> {
        self.write_type_table(out, generic_parameters, None, None, |def| {
            super::store::declaration_number(def, generic_parameters)
        })
    }

    fn write_type_table(
        &self,
        out: &mut impl Write,
        generic_parameters: &[DefId],
        view: Option<SemanticView>,
        typed_graph: Option<&Graph>,
        number: impl Fn(DefId) -> usize,
    ) -> io::Result<()> {
        let semantics = view.is_some();
        let traits = matches!(view, Some(SemanticView::Trait | SemanticView::Generic));
        let source_types = typed_graph.is_some_and(Graph::source_provider);
        let const_parameters = (semantics
            || typed_graph.is_some_and(|graph| graph.requests_feature("repr_simd")))
        .then_some(generic_parameters);
        for (id, &shape) in self.shapes.iter().enumerate() {
            write!(out, "type {id} ")?;
            match shape {
                Shape::Never => writeln!(out, "never")?,
                Shape::Foreign(def) => writeln!(out, "foreign def={}", number(def))?,
                Shape::Primitive(kind) => writeln!(out, "primitive {}", kind.name())?,
                Shape::Pattern(base, restriction) => {
                    let mut pattern = String::new();
                    self.describe_pattern(&mut pattern, base, restriction)
                        .map_err(|_| crate::source::Missing("formatted type pattern"))?;
                    writeln!(out, "pattern base={base} constraint={pattern}")?;
                }
                Shape::Tuple(list) => {
                    write!(out, "tuple ")?;
                    types(out, self.lists.get(list))?;
                    writeln!(out)?;
                }
                Shape::Array(element, length) => writeln!(
                    out,
                    "array element={element} length={}",
                    array_length(length)
                )?,
                Shape::DependentArray(element, param) => {
                    if const_parameters.is_some() {
                        write!(out, "array element={element} length=")?;
                        self.write_const(
                            out,
                            ConstArgument::Parameter(param),
                            const_parameters,
                            "parameter",
                        )?;
                        writeln!(out)?;
                    } else {
                        writeln!(out, "array element={element} length-param={param}")?;
                    }
                }
                Shape::Parameter(def, _) => {
                    let (owner, index) = self.parameter_origins[&def];
                    writeln!(out, "parameter def={} index={index}", number(owner))?;
                }
                Shape::Opaque(id, _, regions, arguments) => {
                    if view == Some(SemanticView::Generic)
                        || typed_graph.is_some_and(|graph| graph.written_async_function(id.owner))
                    {
                        write!(out, "opaque id={} arguments=[", id.index)?;
                    } else {
                        write!(out, "opaque-return def={} arguments=[", number(id.owner))?;
                    }
                    self.write_applied_arguments(out, regions, arguments, generic_parameters)?;
                    writeln!(out)?;
                }
                Shape::Generator(def, item, _) => {
                    writeln!(out, "generator def={} item={item}", number(def))?;
                }
                Shape::Future(id, regions, arguments) => {
                    write!(out, "future opaque={}  arguments=[", id.index)?;
                    self.write_applied_arguments(out, regions, arguments, generic_parameters)?;
                    writeln!(out)?;
                }
                Shape::Coroutine(def, arguments) => {
                    write!(out, "coroutine def={} arguments=[", number(def))?;
                    self.write_applied_arguments(out, List::EMPTY, arguments, generic_parameters)?;
                    writeln!(out)?;
                }
                Shape::Object(region, bounds) => {
                    if let Some(graph) = typed_graph {
                        self.write_dynamic_type(
                            out,
                            graph,
                            (region, bounds),
                            generic_parameters,
                            &number,
                        )?;
                    } else {
                        writeln!(out, "trait-object lifetime={region}")?;
                    }
                }
                Shape::Projection(member, subject, lifetimes, arguments) => {
                    if !traits
                        && typed_graph.is_none()
                        && self.is_formal_projection(member, TypeId::new(id))
                    {
                        writeln!(out, "parameter def={} index=0", number(member))?;
                        continue;
                    }
                    write!(
                        out,
                        "projection def={} self={subject} trait={} arguments=[",
                        number(member),
                        number(self.declaring_trait(member))
                    )?;
                    self.write_applied_arguments(out, lifetimes, arguments, generic_parameters)?;
                    let (regions, arguments) = self.arguments.family_arguments(arguments);
                    write!(out, " family arguments=[")?;
                    self.write_applied_arguments(out, regions, arguments, generic_parameters)?;
                    writeln!(out)?;
                }
                Shape::Slice(element) => writeln!(out, "slice element={element}")?,
                Shape::Pointer(mutable, pointee) => {
                    writeln!(out, "pointer mutable={mutable} pointee={pointee}")?;
                }
                Shape::Reference(mutable, region, referent) => writeln!(
                    out,
                    "reference mutable={mutable} region={region} referent={referent}"
                )?,
                Shape::Function {
                    binders,
                    parameters,
                    result,
                    unsafe_,
                    abi,
                    variadic,
                } => {
                    write!(out, "function binders={binders} parameters=")?;
                    types(out, self.lists.get(parameters))?;
                    write!(out, " result={result} unsafe={unsafe_}")?;
                    if abi != Abi::Rust {
                        write!(out, " abi={abi:?} variadic={variadic}")?;
                    }
                    writeln!(out)?;
                }
                Shape::Aggregate(def, _, regions, arguments) => {
                    write!(out, "aggregate def={}", number(def))?;
                    if semantics && arguments != List::EMPTY {
                        write!(out, " arguments=[")?;
                        self.write_applied_arguments(out, regions, arguments, generic_parameters)?;
                    } else if semantics {
                        self.write_regions(out, regions)?;
                    } else {
                        if source_types {
                            self.write_regions(out, regions)?;
                        }
                        self.write_arguments(out, arguments, const_parameters)?;
                    }
                    writeln!(out)?;
                }
                Shape::Closure(id, signature, arguments, environment) => {
                    write!(
                        out,
                        "closure id={} signature={signature} environment={environment}",
                        id.0
                    )?;
                    if arguments == List::EMPTY {
                        write!(out, " arguments=[]")?;
                    } else {
                        self.write_arguments(out, arguments, const_parameters)?;
                    }
                    writeln!(out)?;
                }
                Shape::Item(def, signature, arguments, regions) => {
                    write!(
                        out,
                        "function-item def={} signature={signature}",
                        number(def)
                    )?;
                    if semantics && arguments != List::EMPTY {
                        write!(out, " arguments=[")?;
                        self.write_applied_arguments(out, regions, arguments, generic_parameters)?;
                    } else if semantics {
                        self.write_regions(out, regions)?;
                    } else {
                        self.write_arguments(out, arguments, const_parameters)?;
                    }
                    writeln!(out)?;
                }
            }
        }
        Ok(())
    }

    fn write_dynamic_type(
        &self,
        out: &mut impl Write,
        graph: &Graph,
        (region, bounds): (Region, List),
        parameters: &[DefId],
        number: &impl Fn(DefId) -> usize,
    ) -> io::Result<()> {
        let bounds = self.object_bound_list(bounds);
        let principal = if let Some(&ObjectBound::Principal(definition, inputs)) = bounds.first() {
            write!(out, "dynamic principal={}", number(definition))?;
            Some(inputs)
        } else {
            write!(out, "dynamic principal=-")?;
            None
        };
        let arity = |inputs: store::ObjectInputs| {
            self.arguments.get(inputs.arguments).len()
                + self.region_lists.get(inputs.lifetimes).len()
        };
        write!(
            out,
            " trait-arguments={} auto=[",
            principal.map_or(0, arity)
        )?;
        let mut first = true;
        for bound in bounds {
            if let ObjectBound::Marker(def) = *bound {
                if !std::mem::replace(&mut first, false) {
                    write!(out, ",")?;
                }
                write!(out, "{}", graph.names.get(graph.def(def).name))?;
            }
        }
        write!(out, "] bindings=[")?;
        first = true;
        for bound in bounds {
            if let ObjectBound::Equality(member, inputs, _) = *bound {
                if !std::mem::replace(&mut first, false) {
                    write!(out, ",")?;
                }
                write!(
                    out,
                    "{}@{}/{}",
                    number(member),
                    number(self.declaring_trait(member)),
                    arity(inputs)
                )?;
            }
        }
        write!(
            out,
            "] binders={} region={region} arguments=[",
            principal.map_or(0, |inputs| inputs.binders)
        )?;
        first = true;
        for bound in bounds {
            let (inputs, result) = match *bound {
                ObjectBound::Principal(_, inputs) => (inputs, None),
                ObjectBound::Equality(_, inputs, result) => (inputs, Some(result)),
                _ => continue,
            };
            for region in self.region_lists.get(inputs.lifetimes) {
                if !std::mem::replace(&mut first, false) {
                    write!(out, ",")?;
                }
                write!(out, "region:{region}")?;
            }
            let args = self.arguments.get(inputs.arguments);
            for argument in args.iter().copied().chain(result.map(Into::into)) {
                if !std::mem::replace(&mut first, false) {
                    write!(out, ",")?;
                }
                self.write_type_argument(out, argument, Some(parameters))?;
            }
        }
        writeln!(out, "]")
    }

    fn write_regions(&self, out: &mut impl Write, regions: List) -> io::Result<()> {
        if regions != List::EMPTY {
            write!(out, " regions=[")?;
            for (index, region) in self.region_lists.get(regions).iter().enumerate() {
                if index != 0 {
                    write!(out, ",")?;
                }
                write!(out, "{region}")?;
            }
            write!(out, "]")?;
        }
        Ok(())
    }

    fn write_arguments(
        &self,
        out: &mut impl Write,
        arguments: List,
        semantics: Option<&[DefId]>,
    ) -> io::Result<()> {
        if arguments == List::EMPTY {
            return Ok(());
        }
        write!(out, " arguments=[")?;
        for (index, &argument) in self.arguments.get(arguments).iter().enumerate() {
            if index != 0 {
                write!(out, ",")?;
            }
            self.write_type_argument(out, argument, semantics)?;
        }
        write!(out, "]")
    }

    fn write_type_argument(
        &self,
        out: &mut impl Write,
        argument: Argument,
        semantics: Option<&[DefId]>,
    ) -> io::Result<()> {
        match argument {
            Argument::Type(ty) => write!(out, "type:{}", ty.resolved_type()?),
            Argument::Const(value) => self.write_const(out, value, semantics, "const-parameter"),
        }
    }

    fn write_applied_arguments(
        &self,
        out: &mut impl Write,
        lifetimes: List,
        arguments: List,
        generic_parameters: &[DefId],
    ) -> io::Result<()> {
        let mut first = true;
        for region in self.region_lists.get(lifetimes) {
            if !std::mem::replace(&mut first, false) {
                write!(out, ",")?;
            }
            write!(out, "region:{region}")?;
        }
        for &argument in self.arguments.get(arguments) {
            if !std::mem::replace(&mut first, false) {
                write!(out, ",")?;
            }
            self.write_type_argument(out, argument, Some(generic_parameters))?;
        }
        write!(out, "]")
    }

    fn write_const(
        &self,
        out: &mut impl Write,
        value: ConstArgument,
        semantics: Option<&[DefId]>,
        parameter: &str,
    ) -> io::Result<()> {
        match value {
            ConstArgument::Scalar { ty, bits } if semantics.is_some() => {
                write!(out, "const:{ty}:0x{:032x}", u128::from_ne_bytes(bits))
            }
            ConstArgument::Scalar { ty, bits } => {
                write!(out, "const:{ty}:{}", u128::from_ne_bytes(bits))
            }
            ConstArgument::Aggregate { ty, value } => write!(out, "const-aggregate:{ty}:{value}"),
            ConstArgument::Variant { ty, ordinal } => write!(out, "const-variant:{ty}:{ordinal}"),
            ConstArgument::Parameter(def) => {
                if let Some(parameters) = semantics {
                    let (owner, index) = self.parameter_origins[&def];
                    let owner = store::declaration_number(owner, parameters);
                    write!(out, "{parameter}:{owner}:{index}")
                } else {
                    write!(out, "const-param:{def}")
                }
            }
            ConstArgument::Infer(_) => unreachable!(),
        }
    }
}

impl RegionFact {
    pub(super) fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match *self {
            RegionFact::Equal { body, regions, .. }
            | RegionFact::AliasEqual { body, regions, .. } => {
                let [left, right] = RegionFact::equality_regions(regions);
                writeln!(out, "region-equal body={body} left={left} right={right}")?;
            }
            RegionFact::FamilyRegion {
                body,
                source,
                regions,
            } => {
                let [longer, shorter] = RegionFact::equality_regions(regions);
                writeln!(
                    out,
                    "region-outlives body={body} source={source} longer={longer} shorter={shorter} pending"
                )?;
            }
            RegionFact::FamilyType {
                body,
                source,
                ty,
                target,
            } => {
                let shorter = RegionFact::unpack_region(target);
                writeln!(
                    out,
                    "type-outlives body={body} source={source} type={ty} shorter={shorter} pending"
                )?;
            }
            RegionFact::ClosureInput { body, caller, slot } => writeln!(
                out,
                "closure-input-region body={body} caller={caller} slot={slot}"
            )?,
            RegionFact::ClosureArgument {
                body,
                shared,
                local,
            } => {
                let local = Self::unpack_region(local);
                writeln!(
                    out,
                    "closure-argument-region body={body} shared={shared} local={local}"
                )?;
            }
            RegionFact::ClosureReceiver {
                body,
                lexical,
                input,
            } => writeln!(
                out,
                "closure-receiver-region body={body} lexical={lexical} input={input}"
            )?,
            RegionFact::ClosureCapture { .. }
            | RegionFact::ClosureRequirement { .. }
            | RegionFact::BoundInput { .. } => {}
            RegionFact::Variable {
                body,
                source,
                region,
                origin,
            } => writeln!(
                out,
                "region-var {region} body={body} source={source} origin={} pending",
                match origin {
                    RegionOrigin::Annotation | RegionOrigin::CallableAnnotation => "annotation",
                    RegionOrigin::Inference
                    | RegionOrigin::LocalInput
                    | RegionOrigin::ClosureResult => "inference",
                    RegionOrigin::ItemArgument | RegionOrigin::ResultArgument => "item-argument",
                    RegionOrigin::CallArgument => "call-argument",
                    RegionOrigin::ExpressionBorrow => "expression-borrow",
                    RegionOrigin::PatternBorrow => "pattern-borrow",
                    RegionOrigin::PatternInput => "pattern-input",
                    RegionOrigin::UniversalAlias => "universal-alias",
                    RegionOrigin::QuantifiedProof
                    | RegionOrigin::QuantifiedUniversal(_)
                    | RegionOrigin::QuantifiedWitness(_)
                    | RegionOrigin::ConstantDeclarationProof => "quantified-proof",
                    RegionOrigin::ProjectionBinder => "projection-binder",
                    RegionOrigin::ProjectionWitness => "projection-witness",
                },
            )?,
            RegionFact::Coercion {
                body,
                source,
                actual,
                expected,
                kind,
            } => writeln!(
                out,
                "region-coercion body={body} source={source} actual={actual} expected={expected} kind={} pending",
                match kind {
                    RegionCoercion::FunctionPointer | RegionCoercion::FunctionCast =>
                        "function-pointer",
                    RegionCoercion::RawPointer | RegionCoercion::RawElement(_) => "raw-pointer",
                    RegionCoercion::Reborrow => "reborrow",
                    RegionCoercion::ArrayToSlice => "array-to-slice",
                    RegionCoercion::SameShape
                    | RegionCoercion::CallInput
                    | RegionCoercion::ProjectedArgument
                    | RegionCoercion::LocalInput => "same-shape",
                },
            )?,
            RegionFact::DiscardedRepeat {
                body,
                source,
                actual,
                expected,
                ..
            } => writeln!(
                out,
                "region-coercion body={body} source={source} actual={actual} expected={expected} kind=discarded-repeat pending",
            )?,
        }
        Ok(())
    }
}

fn types(out: &mut impl Write, types: &[TypeId]) -> io::Result<()> {
    write!(out, "[")?;
    for (i, ty) in types.iter().enumerate() {
        if i != 0 {
            write!(out, ",")?;
        }
        write!(out, "{ty}")?;
    }
    write!(out, "]")
}

impl Scalar {
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let site = self.site;
        write!(out, "scalar {site} ")?;
        self.write_value(out)?;
        writeln!(out)
    }

    pub(super) fn write_value(&self, out: &mut impl Write) -> io::Result<()> {
        let bits = u128::from_ne_bytes(self.bits);
        match self.kind {
            ScalarKind::Integer => write!(out, "integer bits=0x{bits:032x}"),
            ScalarKind::Float(kind) => write!(
                out,
                "{} bits=0x{bits:0width$x}",
                kind.spelling(),
                width = kind.hex_digits()
            ),
            ScalarKind::Bool => write!(out, "bool {}", bits != 0),
            ScalarKind::Char => write!(out, "char U+{bits:06X}"),
        }
    }
}

impl Operation<TypeId> {
    fn write(self, out: &mut impl Write, site: Site, source_provider: bool) -> io::Result<()> {
        match self {
            Self::Unary(op, operand, literal) => writeln!(
                out,
                "operation {site} unary {} operand={operand} literal={literal}",
                op.spelling()
            ),
            Self::Borrow(_) => writeln!(out, "operation {site} borrow"),
            Self::RawAddress { mutable, readdress } => {
                writeln!(
                    out,
                    "operation {site} raw-address mutable={mutable} readdress={readdress}"
                )
            }
            Self::Dereference(_) => writeln!(out, "operation {site} deref"),
            Self::IndexDynamic => writeln!(out, "operation {site} index length=dynamic"),
            Self::IndexDeref(_, count, dynamic) => {
                let length = if dynamic { "dynamic" } else { "fixed" };
                writeln!(out, "operation {site} index length={length} derefs={count}")
            }
            Self::Binary(op, left, right) => writeln!(
                out,
                "operation {site} binary {} left={left} right={right}",
                punctuation(op)
            ),
            Self::Assign(def, op, left, right) => writeln!(
                out,
                "operation {site} assign def={def} operator={} left={left} right={right}",
                punctuation(op)
            ),
            Self::AssignProject(op, left, right) if source_provider => {
                write!(out, "operation {site} assign-place operator=")?;
                if op == BinaryOp::Assign {
                    write!(out, "None")?;
                } else {
                    write!(out, "Some({})", punctuation(op))?;
                }
                writeln!(out, " left={left} right={right}")
            }
            Self::AssignProject(op, left, right) => writeln!(
                out,
                "operation {site} assign-projection operator={} left={left} right={right}",
                punctuation(op)
            ),
            Self::Cast(kind, source, target) => writeln!(
                out,
                "operation {site} cast {kind:?} source={source} target={target}"
            ),
            Self::Call(signature)
            | Self::CallDeref(signature, _)
            | Self::CallBorrow(signature, ..)
            | Self::CallDerefChain(signature, ..)
            | Self::CallBorrowDerefChain(signature, ..)
            | Self::MethodDeref(signature, ..) => {
                writeln!(out, "operation {site} call signature={signature}")
            }
            Self::Aggregate(op) | Self::FieldDeref(op, ..) => {
                let (kind, id) = match op {
                    AggregateOp::Constructor(id) => {
                        return writeln!(out, "operation {site} construct variant={id}");
                    }
                    AggregateOp::Field(id) if source_provider => {
                        return writeln!(out, "operation {site} field Nominal(FieldId({id}))");
                    }
                    AggregateOp::Field(id) => ("field", id),
                    AggregateOp::TupleField(id) => ("tuple-field", id),
                };
                writeln!(out, "operation {site} {kind} id={id}")
            }
            Self::Predicate => unreachable!("predicate edges are specific to LowIR"),
            Self::Await(plan) => writeln!(out, "operation {site} await plan={plan}"),
            Self::Generator
            | Self::AsyncBlock
            | Self::Coroutine
            | Self::CompoundCall(..)
            | Self::OperatorCall(..)
            | Self::ComparisonCall(..)
            | Self::IndexCall(..)
            | Self::IndexRange(..)
            | Self::DerefCall(_)
            | Self::For(_)
            | Self::ClosureMention
            | Self::ConstantRepeat
            | Self::AssemblySymbol(_) => Ok(()),
        }
    }
}

pub(super) fn punctuation(op: BinaryOp) -> &'static str {
    use BinaryOp::{
        Add, AddAssign, And, AndAssign, Assign, BitAnd, BitOr, BitXor, Div, DivAssign, Eq, Ge, Gt,
        Le, Lt, Mul, MulAssign, Ne, Or, OrAssign, Rem, RemAssign, Shl, ShlAssign, Shr, ShrAssign,
        Sub, SubAssign, XorAssign,
    };
    match op {
        Assign => "=",
        Add | AddAssign => "Plus",
        Sub | SubAssign => "Minus",
        Mul | MulAssign => "Star",
        Div | DivAssign => "Slash",
        Rem | RemAssign => "Percent",
        And => "AndAnd",
        Or => "OrOr",
        BitAnd | AndAssign => "And",
        BitOr | OrAssign => "Or",
        BitXor | XorAssign => "Caret",
        Shl | ShlAssign => "ShiftLeft",
        Shr | ShrAssign => "ShiftRight",
        Eq => "EqualEqual",
        Ne => "BangEqual",
        Lt => "Less",
        Le => "LessEqual",
        Gt => "Greater",
        Ge => "GreaterEqual",
    }
}
