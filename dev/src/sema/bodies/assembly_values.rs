//! Assembly operands share ordinary inference, place checks and the current unsafe context.
use super::{Checker, DefKind, Error, Kind, NodeId, Target, TermId, Type, TypeId, Work};
use crate::{
    sema::target_features::FeatureSet,
    syntax::assembly::{self, Direction, PhysicalRegister, Register},
    types::{Primitive, aggregate::SimdShape},
};
const INCOMPATIBLE: &str = "assembly operand type is incompatible with register class";
#[derive(Default)]
pub(crate) struct Facts {
    pub(crate) contexts: crate::support::hash::HashMap<
        crate::resolve::unit::NodeKey,
        crate::support::crates::generics::source::CallSafety,
    >,
    pub(super) naked: crate::support::hash::HashSet<crate::resolve::unit::NodeKey>,
    pub(crate) globals: Vec<super::global_assembly::Assembly>,
}

impl Checker<'_> {
    pub(super) fn enter_assembly(
        &mut self,
        node: NodeId,
        args: crate::syntax::ast::List,
    ) -> Result<(), Error> {
        let ast = &self.report.package.unit(self.state.file).configured.ast;
        let origin = assembly::origin_options(ast, args);
        if origin == assembly::NAKED {
            self.require_naked_owner(node)?;
        } else if origin != assembly::GLOBAL {
            self.require_unsafe(node, "inline assembly requires an unsafe context")?;
            self.retain_assembly_context(node)?;
        }
        if (!self.state.in_function && origin != assembly::GLOBAL)
            || self
                .state
                .environment_owner
                .is_some_and(|id| self.facts.is_const_function(id))
        {
            return Err(self.error(node, crate::support::initial_assembly::CONSTANT));
        }
        let unit = self.report.package.unit(self.state.file);
        for &arg in unit.configured.ast.list(args) {
            if let Kind::AssemblyOperand {
                input,
                output,
                direction,
                ..
            } = unit.configured.ast.node(arg).kind
            {
                if direction == Direction::Label {
                    continue;
                }
                if let Some(out) = output {
                    self.mark_union_write(out)?;
                    self.mark_mutable_language_place(out)?;
                }
                if let Some(input) = input {
                    if direction == Direction::Sym {
                        self.state.raw_address_places.insert(input);
                    }
                    self.state.children.push(input);
                }
                if output != input {
                    self.state.children.extend(output);
                }
            }
        }
        let unit = self.report.package.unit(self.state.file);
        let args = unit.configured.ast.list(args);
        self.assembly_labels(node, args)?;
        if args.iter().any(|&arg| {
            matches!(self.kind(arg), Kind::AssemblyOptions(bits) if bits & assembly::MAY_UNWIND != 0)
        }) && !self.report.package.requested_asm_unwind()
            .map_err(|message| self.error(node, message))?
        {
            return Err(self.error(node, "assembly may_unwind requires asm_unwind"));
        }
        Ok(())
    }
    pub(super) fn module_assembly(
        &mut self,
        site: crate::resolve::unit::NodeKey,
        module: crate::resolve::package::ModuleId,
    ) -> Result<(), Error> {
        self.begin_constant(site, TypeId::UNIT, module, super::TypePrivacy::Checked);
        self.state.completion = super::readiness::Completion::Ordinary;
        self.start_body(site.node)?;
        let dependency = self.advance_body()?;
        self.require_complete_body(dependency)?;
        self.retain_module_assembly(site)
    }
    fn assembly_labels(&mut self, node: NodeId, args: &[NodeId]) -> Result<(), Error> {
        let mut has_output = false;
        let mut has_label = false;
        for &arg in args.iter().rev() {
            if let Kind::AssemblyOperand {
                direction,
                input,
                output,
                ..
            } = self.kind(arg)
            {
                has_output |= output.is_some();
                if direction == Direction::Label {
                    let block =
                        input.ok_or_else(|| self.error(arg, "assembly label lacks its block"))?;
                    has_label = true;
                    self.state.work.push(Work::AssemblyLabel(block));
                }
            }
        }
        if has_label
            && has_output
            && !self
                .report
                .package
                .requested_asm_goto_with_outputs()
                .map_err(|message| self.error(node, message))?
        {
            return Err(self.error(
                node,
                "assembly labels with outputs require asm_goto_with_outputs",
            ));
        }
        Ok(())
    }
    pub(super) fn enter_assembly_label(&mut self, block: NodeId) -> Result<(), Error> {
        let unit = self.known(block, TypeId::UNIT)?;
        let enclosing = std::mem::take(&mut self.state.safety);
        self.state.work.push(Work::LeaveAssemblyLabel(enclosing));
        self.state.work.push(Work::Enter(block, Some(unit)));
        Ok(())
    }
    pub(super) fn assembly_result(
        &mut self,
        node: NodeId,
        args: crate::syntax::ast::List,
    ) -> Result<TermId, Error> {
        self.state.checks.push(node);
        let ast = &self.report.package.unit(self.state.file).configured.ast;
        let rows = ast.list(args);
        let noreturn = assembly::origin_options(ast, args) == assembly::NAKED || rows.iter().any(|&arg| {
            matches!(ast.node(arg).kind, Kind::AssemblyOptions(bits) if bits & assembly::NORETURN != 0)
        });
        let rejoins = rows.iter().any(|&arg| {
            matches!(ast.node(arg).kind,
                Kind::AssemblyOperand { direction: Direction::Label, input: Some(block), .. }
                    if !self.state.diverges[block.get() as usize])
        });
        self.known(
            node,
            if noreturn && !rejoins {
                TypeId::NEVER
            } else {
                TypeId::UNIT
            },
        )
    }
    pub(super) fn validate_assembly(
        &mut self,
        node: NodeId,
        args: crate::syntax::ast::List,
    ) -> Result<(), Error> {
        let unit = self.report.package.unit(self.state.file);
        let count = unit.configured.ast.list(args).len();
        self.report
            .prepare_assembly(self.key(node), count, count.saturating_mul(256))?;
        let available = self.assembly_features(node)?;
        let mut explicit: Vec<(PhysicalRegister, bool, bool, bool)> = Vec::with_capacity(count);
        let mut classes = Vec::with_capacity(count);
        let unit = self.report.package.unit(self.state.file);
        for &arg in unit.configured.ast.list(args) {
            let Kind::AssemblyOperand {
                register,
                input,
                output,
                direction,
                ..
            } = unit.configured.ast.node(arg).kind
            else {
                continue;
            };
            if let Some(out) = output {
                self.assignment_target(node, out)?;
            }
            if let (Some(input), Some(output)) = (input, output)
                && !self.compatible_tied_assembly_types(self.ty(input)?, self.ty(output)?)
            {
                return Err(self.error(
                    arg,
                    "assembly tied input and output must have the same type or be same-size integers or pointers",
                ));
            }
            if direction == Direction::Label {
                classes.push(None);
                continue;
            }
            if matches!(direction, Direction::Const | Direction::Sym) {
                let operand = input.ok_or_else(|| self.error(arg, "missing assembly operand"))?;
                self.assembly_nonregister(operand, direction)?;
                classes.push(None);
                continue;
            }
            let register =
                register.ok_or_else(|| self.error(arg, "assembly operand has no register"))?;
            let class = unit
                .assembly_register(register)
                .map_err(|e| self.error(arg, e.message))?;
            let bank = class.class();
            let physical = class.physical();
            if physical.is_none() || input.is_some() || output.is_some() {
                self.check_assembly_bank(arg, bank, physical, available)?;
            }
            if let Some(physical) = physical {
                let late = matches!(direction, Direction::LateOut | Direction::InLateOut);
                let reads = input.is_some();
                let writes = output.is_some()
                    || matches!(
                        direction,
                        Direction::Out
                            | Direction::LateOut
                            | Direction::InOut
                            | Direction::InLateOut
                    );
                if explicit.iter().any(|&(register, r, w, l)| {
                    register == physical
                        && ((reads && r)
                            || (writes && w)
                            || (reads && w && !l)
                            || (writes && r && !late))
                }) {
                    return Err(
                        self.error(arg, "assembly operands overlap the same explicit register")
                    );
                }
                explicit.push((physical, reads, writes, late));
            }
            for operand in [input, output].into_iter().flatten() {
                self.assembly_type(operand, bank, available)?;
            }
            classes.push(Some(bank));
        }
        self.assembly_modifiers(args, &classes)
    }
    fn compatible_tied_assembly_types(&self, input: TypeId, output: TypeId) -> bool {
        if input == output {
            return true;
        }
        let integer_width = |ty| match self.facts.types.kind(ty) {
            Some(Type::Primitive(primitive)) => primitive.integer().map(|(_, bits)| bits),
            Some(Type::Function { .. } | Type::Pointer { .. }) => Some(64),
            _ => None,
        };
        integer_width(input).is_some_and(|bits| integer_width(output) == Some(bits))
    }
    fn check_assembly_bank(
        &self,
        node: NodeId,
        bank: Register,
        physical: Option<PhysicalRegister>,
        available: FeatureSet,
    ) -> Result<(), Error> {
        if physical == Some(PhysicalRegister::Mask(0)) {
            return Err(self.error(node, "assembly register k0 can only be clobbered"));
        }
        if matches!(bank, Register::Clobber(..)) {
            return Err(self.error(
                node,
                "assembly register class is clobber-only and requires an explicit discarded output",
            ));
        }
        let missing = match bank {
            Register::Xmm if !available.supports_xmm() => Some("sse"),
            Register::Ymm if !available.supports_ymm() => Some("avx"),
            Register::Zmm | Register::Kreg if !available.supports_zmm() => Some("avx512f"),
            _ => None,
        };
        if let Some(name) = missing {
            return Err(self.error(
                node,
                format!("assembly register class requires the {name} target feature"),
            ));
        }
        Ok(())
    }
    fn assembly_nonregister(&self, operand: NodeId, direction: Direction) -> Result<(), Error> {
        let ty = self.facts.types.kind(self.ty(operand)?);
        if direction == Direction::Const {
            if matches!(ty, Some(Type::Primitive(p)) if p.integer().is_some()) {
                return Ok(());
            }
            return Err(self.error(operand, "assembly const operand must have an integer type"));
        }
        if matches!(
            self.kind(operand),
            Kind::Name(..) | Kind::Path { .. } | Kind::Qualified { .. }
        ) {
            if matches!(ty, Some(Type::FunctionItem { .. })) {
                return Ok(());
            }
            if let Some(Target::Definition(id)) = self
                .facts
                .node(self.key(operand))
                .and_then(|fact| fact.reference)
                && self.report.resolution.definitions[id.0 as usize].kind == DefKind::Static
            {
                return Ok(());
            }
        }
        Err(self.error(
            operand,
            "assembly sym operand must name a function or static",
        ))
    }
    pub(super) fn assembly_features(&mut self, node: NodeId) -> Result<FeatureSet, Error> {
        let key = self.key(node);
        let baseline = FeatureSet::target_baseline(
            |growth| self.report.prepare_assembly(key, growth.work, growth.bytes),
            |message| self.error(node, message),
        )?;
        Ok(baseline.union(self.target_body_features(node)?))
    }
    fn assembly_modifiers(
        &self,
        args: crate::syntax::ast::List,
        classes: &[Option<Register>],
    ) -> Result<(), Error> {
        let unit = self.report.package.unit(self.state.file);
        for &template in unit.configured.ast.list(args) {
            let Kind::AssemblyTemplate { pieces, .. } = unit.configured.ast.node(template).kind
            else {
                continue;
            };
            for &piece in unit.configured.ast.list(pieces) {
                let Kind::AssemblyPlaceholder {
                    operand, modifier, ..
                } = unit.configured.ast.node(piece).kind
                else {
                    continue;
                };
                let class = classes
                    .get(operand as usize)
                    .ok_or_else(|| self.error(template, "assembly placeholder lost its operand"))?;
                if modifier != 0 {
                    let valid = match *class {
                        Some(Register::General | Register::Explicit { xmm: false, .. }) => {
                            b"lxer".contains(&modifier)
                        }
                        Some(Register::Abcd) => b"lhxer".contains(&modifier),
                        Some(
                            Register::Byte
                            | Register::Kreg
                            | Register::ExplicitMask(_)
                            | Register::Clobber(..),
                        )
                        | None => false,
                        Some(
                            Register::Xmm
                            | Register::Ymm
                            | Register::Zmm
                            | Register::Explicit { xmm: true, .. },
                        ) => b"xyz".contains(&modifier),
                    };
                    if !valid {
                        return Err(self.error(
                            template,
                            "assembly register modifier is not supported by its class",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
    fn assembly_type(
        &self,
        node: NodeId,
        class: Register,
        available: FeatureSet,
    ) -> Result<(), Error> {
        let ty = self.ty(node)?;
        let (bytes, float, vector) = match self.facts.types.kind(ty) {
            Some(Type::Primitive(p)) => {
                let bytes = match p {
                    Primitive::U8 | Primitive::I8 => 1,
                    Primitive::U16 | Primitive::I16 | Primitive::F16 => 2,
                    Primitive::U32 | Primitive::I32 | Primitive::F32 => 4,
                    Primitive::U64
                    | Primitive::I64
                    | Primitive::Usize
                    | Primitive::Isize
                    | Primitive::F64 => 8,
                    Primitive::U128 | Primitive::I128 | Primitive::F128 => 16,
                    _ => {
                        return Err(self.error(
                            node,
                            "type is not supported as an assembly register operand",
                        ));
                    }
                };
                (bytes, p.is_float(), false)
            }
            Some(Type::Function { .. }) => (8, false, false),
            Some(Type::Pointer { pointee, .. })
                if self.facts.types.is_sized(pointee) == Some(true) =>
            {
                (8, false, false)
            }
            Some(Type::Adt(..)) => {
                match class {
                    Register::Ymm => ymm_operand(&*self.facts, ty)
                        .map_err(|message| self.error(node, message))?,
                    Register::Zmm => zmm_operand(&*self.facts, ty)
                        .map_err(|message| self.error(node, message))?,
                    Register::Kreg => return Err(self.error(node, INCOMPATIBLE)),
                    _ => self.assembly_simd_type(node, ty)?,
                }
                (16, false, true)
            }
            _ => return Err(self.error(
                node,
                "assembly SIMD and unresolved operands require their genuine type representation",
            )),
        };
        let valid = match class {
            Register::Explicit {
                xmm: false,
                bytes: 1,
                ..
            }
            | Register::Byte => !float && bytes == 1,
            Register::General | Register::Abcd | Register::Explicit { xmm: false, .. } => {
                matches!(bytes, 2 | 4 | 8) && !vector
            }
            Register::Xmm
            | Register::Ymm
            | Register::Zmm
            | Register::Explicit { xmm: true, .. } => {
                if bytes == 16
                    && !float
                    && !vector
                    && !self
                        .report
                        .package
                        .requested_asm_experimental_reg()
                        .map_err(|message| self.error(node, message))?
                {
                    return Err(self.error(
                        node,
                        "128-bit integer assembly operands require asm_experimental_reg",
                    ));
                }
                matches!(bytes, 4 | 8 | 16) || (float && bytes == 2)
            }
            Register::Kreg | Register::ExplicitMask(_) if float || vector => false,
            Register::Kreg | Register::ExplicitMask(_)
                if matches!(bytes, 4 | 8) && !available.supports_wide_masks() =>
            {
                return Err(self.error(
                    node,
                    "assembly kreg operand of 32 or 64 bits requires the avx512bw target feature",
                ));
            }
            Register::Kreg | Register::ExplicitMask(_) => bytes <= 8,
            Register::Clobber(..) => false,
        };
        if valid {
            Ok(())
        } else {
            Err(self.error(node, INCOMPATIBLE))
        }
    }
    fn assembly_simd_type(&self, node: NodeId, ty: TypeId) -> Result<(), Error> {
        simd_operand(&*self.facts, ty).map_err(|message| self.error(node, message))
    }
}
/// An `xmm_reg` vector: exactly 128 bits of supported numeric lanes. The
/// local checker and every imported body's re-proof share this one check.
pub(crate) fn simd_operand(
    facts: &crate::sema::model::Declarations,
    ty: TypeId,
) -> Result<(), &'static str> {
    if simd_bits(facts, ty)? == Some(128) {
        Ok(())
    } else {
        Err("assembly xmm vector requires exactly 128 bits of supported numeric lanes")
    }
}
/// A `ymm_reg` vector: 128 or 256 bits of supported numeric lanes, re-proved
/// for both local and imported bodies.
pub(crate) fn ymm_operand(
    facts: &crate::sema::model::Declarations,
    ty: TypeId,
) -> Result<(), &'static str> {
    if matches!(simd_bits(facts, ty)?, Some(128 | 256)) {
        Ok(())
    } else {
        Err("assembly ymm vector requires 128 or 256 bits of supported numeric lanes")
    }
}
/// A `zmm_reg` vector: 128, 256 or 512 bits of supported numeric lanes,
/// re-proved for both local and imported bodies.
pub(crate) fn zmm_operand(
    facts: &crate::sema::model::Declarations,
    ty: TypeId,
) -> Result<(), &'static str> {
    if matches!(simd_bits(facts, ty)?, Some(128 | 256 | 512)) {
        Ok(())
    } else {
        Err("assembly zmm vector requires 128, 256 or 512 bits of supported numeric lanes")
    }
}
/// The width of a completed genuine vector, or `None` for unsupported lanes.
/// `f16` lanes count, as rustc's `VecF16` types do.
fn simd_bits(
    facts: &crate::sema::model::Declarations,
    ty: TypeId,
) -> Result<Option<u64>, &'static str> {
    let shape = facts.aggregates.simd_shape(&facts.types, ty)?;
    let SimdShape::Ready { lane, count } = shape else {
        return Err("assembly SIMD operand requires its completed genuine representation");
    };
    let bits = match facts.types.kind(lane) {
        Some(Type::Primitive(p)) => match p {
            Primitive::F16 => Some(16),
            Primitive::F32 => Some(32),
            Primitive::F64 => Some(64),
            _ => p
                .integer()
                .map(|(_, bits)| bits)
                .filter(|bits| matches!(bits, 8 | 16 | 32 | 64)),
        },
        _ => None,
    };
    Ok(bits.and_then(|bits| count.checked_mul(u64::from(bits))))
}
