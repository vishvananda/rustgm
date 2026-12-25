//! Partition a finalized `RecordedModule` into balanced, self-contained CGUs.
//!
//! Invariants preserved across CGUs:
//! - Defined globals and vtables reside once in CGU 0.
//! - Any function whose address is taken (global/vtable relocation, `Addr`, `Asm`,
//!   or non-callee value operand) has exactly one canonical definition.
//! - Small non-address-taken internal helpers are cloned as `binding=internal`
//!   into each CGU that directly calls them (within a bounded per-CGU budget)
//!   to preserve `-O3` inlining without cross-CGU calls or object bloat.
//! - Single-caller non-address-taken internal helpers cluster with their caller
//!   so they stay `binding=internal` and dead-strip after inlining.
//! - Any remaining `binding=internal` function or global referenced from another
//!   CGU is promoted once to `binding=default` with `visibility=hidden` and keeps
//!   its full crate-unique symbol name.
//!
//! Partitioning distributes symbols once into per-CGU owner lists and remaps
//! only touched IDs per CGU so work scales with `O(V + E)` rather than
//! `units × symbols`.
use std::collections::VecDeque;
use std::io;
use std::ops::Range;

use crate::backend as abi;
use crate::fasthash::{HashMap, HashSet};

use super::codes::{
    BINDING_DEFAULT, BINDING_INTERNAL, CALL_SIGNATURE, DATA_ADDRESS, DATA_UNALIGNED_ADDRESS,
    FACT_COLD, FACT_FORCE_INLINE, FACT_INLINE_HINT, FACT_LINKAGE, FACT_NO_INLINE, FACT_ROLE,
    FACT_VISIBILITY, OP_ASM, OP_CALL, VALUE_SYMBOL, VISIBILITY_HIDDEN,
};
use super::sink::{BodySpec, FunctionRecord, GlobalRecord, RecordedModule, clone_data, clone_fact};

const MIN_SPLIT_INSTS: usize = 6_000;
const MIN_SPLIT_FUNCS: usize = 64;
const TARGET_INSTS_PER_CGU: usize = 4_500;
const MAX_PARTITION_CGUS: usize = 8;
const MAX_CLONE_DEPTH: usize = 4;

const BIT_FORCE_INLINE: u8 = 1;
const BIT_INLINE_HINT: u8 = 2;
const BIT_NO_INLINE: u8 = 4;
const BIT_COLD: u8 = 8;

/// Choose the deterministic CGU partition count solely from explicit
/// `-C codegen-units=N`, optimization level, and program counts.
/// Host CPU count (`available_parallelism`) must never enter this decision.
pub(super) fn choose_cgu_count(
    requested_cgus: usize,
    opt_level: u32,
    defined_funcs: usize,
    total_insts: usize,
) -> usize {
    if opt_level == 0
        || requested_cgus <= 1
        || defined_funcs < MIN_SPLIT_FUNCS
        || total_insts < MIN_SPLIT_INSTS
    {
        return 1;
    }
    let cap = requested_cgus.min(MAX_PARTITION_CGUS);
    total_insts
        .div_ceil(TARGET_INSTS_PER_CGU)
        .clamp(1, cap)
        .min(defined_funcs)
}

struct Analysis {
    sym_count: usize,
    def_func: Vec<Option<usize>>,
    decl_func: Vec<Option<usize>>,
    def_global: Vec<Option<usize>>,
    decl_global: Vec<Option<usize>>,
    def_globals: Vec<u32>,
    body_of: Vec<Option<usize>>,
    object_name_of: Vec<Option<usize>>,
    sorted_facts: Vec<(u32, u32, u32)>,
    fact_ranges: Vec<Range<usize>>,
    fact_bits: Vec<u8>,
    c_linkage: Vec<bool>,
    is_entry: Vec<bool>,
    address_taken: Vec<bool>,
    direct_callees: Vec<Vec<u32>>,
    all_sym_refs: Vec<Vec<u32>>,
    func_weights: Vec<usize>,
    total_weight: usize,
}

impl Analysis {
    fn build(module: &RecordedModule) -> Self {
        let sym_count = module.symbols.len();
        let mut def_func = vec![None; sym_count];
        let mut decl_func = vec![None; sym_count];
        for (i, func) in module.functions.iter().enumerate() {
            let s = func.symbol as usize;
            if func.defined {
                def_func[s] = Some(i);
            } else {
                decl_func[s] = Some(i);
            }
        }
        let mut def_global = vec![None; sym_count];
        let mut decl_global = vec![None; sym_count];
        let mut def_globals = Vec::new();
        for (i, global) in module.globals.iter().enumerate() {
            let s = global.symbol as usize;
            if global.imported {
                decl_global[s] = Some(i);
            } else {
                def_global[s] = Some(i);
                def_globals.push(global.symbol);
            }
        }
        let mut body_of = vec![None; sym_count];
        for (i, &(sym, _)) in module.bodies.iter().enumerate() {
            body_of[sym as usize] = Some(i);
        }
        let mut object_name_of = vec![None; sym_count];
        for (i, &(sym, _)) in module.object_names.iter().enumerate() {
            object_name_of[sym as usize] = Some(i);
        }

        // Index facts by symbol in one linear counting pass so CGU assembly
        // visits only facts belonging to touched symbols.
        let mut fact_counts = vec![0usize; sym_count];
        let mut fact_bits = vec![0u8; sym_count];
        let mut c_linkage = vec![false; sym_count];
        let mut is_entry = vec![false; sym_count];
        for &(sym, key, val) in &module.facts {
            let s = sym as usize;
            fact_counts[s] += 1;
            if val != 0 {
                match key {
                    FACT_ROLE => is_entry[s] = true,
                    FACT_LINKAGE => c_linkage[s] = true,
                    FACT_FORCE_INLINE => fact_bits[s] |= BIT_FORCE_INLINE,
                    FACT_INLINE_HINT => fact_bits[s] |= BIT_INLINE_HINT,
                    FACT_NO_INLINE => fact_bits[s] |= BIT_NO_INLINE,
                    FACT_COLD => fact_bits[s] |= BIT_COLD,
                    _ => {}
                }
            }
        }
        let mut fact_ranges = Vec::with_capacity(sym_count);
        let mut fact_cursors = Vec::with_capacity(sym_count);
        let mut offset = 0usize;
        for count in fact_counts {
            fact_ranges.push(offset..offset + count);
            fact_cursors.push(offset);
            offset += count;
        }
        let mut sorted_facts = vec![(0, 0, 0); module.facts.len()];
        for &fact in &module.facts {
            let s = fact.0 as usize;
            let pos = fact_cursors[s];
            sorted_facts[pos] = fact;
            fact_cursors[s] = pos + 1;
        }

        let mut address_taken = vec![false; sym_count];
        for &sym in &def_globals {
            if let Some(gi) = def_global[sym as usize] {
                for item in &module.globals[gi].data {
                    if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                        address_taken[item.symbol as usize] = true;
                    }
                }
            }
        }

        let mut direct_callees = vec![Vec::new(); module.bodies.len()];
        let mut all_sym_refs = vec![Vec::new(); module.bodies.len()];
        let mut func_weights = vec![0usize; module.bodies.len()];
        let mut total_weight = 0usize;

        for (bi, (_, body)) in module.bodies.iter().enumerate() {
            let inst_len = body.instructions.len();
            // Weight large functions superlinearly because optimization passes
            // scale superlinearly with body size, preventing two huge functions
            // from clustering into the same CGU.
            let weight =
                inst_len + (inst_len.saturating_mul(inst_len) / 256) + body.layout.len() * 2 + 8;
            func_weights[bi] = weight;
            total_weight = total_weight.saturating_add(weight);
            let mut callees = Vec::new();
            let mut refs = Vec::new();
            for inst in &body.instructions {
                for (op_idx, val) in inst.ops.iter().enumerate() {
                    if val.kind != VALUE_SYMBOL {
                        continue;
                    }
                    let target = val.index;
                    refs.push(target);
                    if inst.op == OP_CALL && op_idx == 0 {
                        if def_func[target as usize].is_some() {
                            callees.push(target);
                        }
                    } else {
                        address_taken[target as usize] = true;
                    }
                }
            }
            for val in &body.operands {
                if val.kind == VALUE_SYMBOL {
                    refs.push(val.index);
                    address_taken[val.index as usize] = true;
                }
            }
            callees.sort_unstable();
            callees.dedup();
            refs.sort_unstable();
            refs.dedup();
            direct_callees[bi] = callees;
            all_sym_refs[bi] = refs;
        }

        Self {
            sym_count,
            def_func,
            decl_func,
            def_global,
            decl_global,
            def_globals,
            body_of,
            object_name_of,
            sorted_facts,
            fact_ranges,
            fact_bits,
            c_linkage,
            is_entry,
            address_taken,
            direct_callees,
            all_sym_refs,
            func_weights,
            total_weight,
        }
    }

    fn is_small_cloneable(&self, module: &RecordedModule, sym: u32) -> bool {
        let s = sym as usize;
        let Some(fi) = self.def_func[s] else {
            return false;
        };
        let Some(bi) = self.body_of[s] else {
            return false;
        };
        if module.functions[fi].binding != BINDING_INTERNAL
            || self.address_taken[s]
            || self.is_entry[s]
            || self.object_name_of[s].is_some()
            || (self.fact_bits[s] & (BIT_NO_INLINE | BIT_COLD)) != 0
        {
            return false;
        }
        let body = &module.bodies[bi].1;
        let insts = body.instructions.len();
        let blocks = body.layout.len();
        if (self.fact_bits[s] & BIT_FORCE_INLINE) != 0 {
            insts <= 64 && blocks <= 12
        } else if (self.fact_bits[s] & BIT_INLINE_HINT) != 0 {
            insts <= 24 && blocks <= 4
        } else {
            insts <= 12 && blocks <= 2
        }
    }
}

/// Reusable, read-only CGU partition plan over a finalized `RecordedModule`.
/// Workers build individual CGUs on demand without materializing all partitions
/// or scanning untouched symbols.
pub(super) struct Plan<'a> {
    module: &'a RecordedModule,
    analysis: Analysis,
    owner_of: Vec<Option<usize>>,
    owned_per_cgu: Vec<Vec<u32>>,
    clones_per_cgu: Vec<Vec<u32>>,
    cross_refs: Vec<bool>,
    n_cgu: usize,
}

impl<'a> Plan<'a> {
    /// Build a partition plan for `target_cgus` (`<= MAX_PARTITION_CGUS`).
    /// Returns `None` without constructing `Analysis` when splitting would
    /// produce only one unit.
    pub(super) fn build(
        module: &'a RecordedModule,
        target_cgus: usize,
        opt_level: u32,
    ) -> io::Result<Option<Self>> {
        let defined_count = module.bodies.len();
        let n_cgu = target_cgus.min(MAX_PARTITION_CGUS).min(defined_count);
        if n_cgu <= 1 || defined_count <= 1 {
            return Ok(None);
        }
        let analysis = Analysis::build(module);
        let live = reachable_defined_funcs(module, &analysis);
        let small: Vec<bool> = (0..analysis.sym_count)
            .map(|s| {
                opt_level > 0
                    && live[s]
                    && u32::try_from(s).is_ok_and(|sym| analysis.is_small_cloneable(module, sym))
            })
            .collect();

        let CguAssignments {
            owner_of,
            owned_per_cgu,
            clones_per_cgu,
        } = assign_cgus(module, &analysis, &live, &small, n_cgu);
        let cross_refs = compute_cross_cgu_refs(module, &analysis, &owned_per_cgu, &clones_per_cgu);
        for (s, &is_cross) in cross_refs.iter().enumerate() {
            if is_cross && analysis.def_func[s].is_some() && owner_of[s].is_none() {
                return Err(io::Error::other(
                    "cross-CGU function missing canonical owner",
                ));
            }
        }
        Ok(Some(Self {
            module,
            analysis,
            owner_of,
            owned_per_cgu,
            clones_per_cgu,
            cross_refs,
            n_cgu,
        }))
    }

    pub(super) fn cgu_count(&self) -> usize {
        self.n_cgu
    }

    /// Assemble one self-contained `RecordedModule` for `cgu_idx`, touching
    /// only symbols, boundaries, assemblies, facts, and object names referenced
    /// by this unit.
    pub(super) fn build_cgu(&self, cgu_idx: usize) -> io::Result<RecordedModule> {
        let owned = &self.owned_per_cgu[cgu_idx];
        let clones = &self.clones_per_cgu[cgu_idx];
        let needs = collect_cgu_needs(self.module, &self.analysis, cgu_idx, owned, clones)?;

        let mut out = RecordedModule::default();
        out.symbols.reserve(needs.syms.len());
        let mut sym_remap =
            HashMap::with_capacity_and_hasher(needs.syms.len(), crate::fasthash::Build);
        for &sym in &needs.syms {
            let s = sym as usize;
            let local_id = abi::count(out.symbols.len())?;
            let is_owned = self.owner_of[s] == Some(cgu_idx);
            let is_cloned = needs.cloned_set.contains(&sym);
            let is_local_only = if is_cloned {
                true
            } else if is_owned {
                self.analysis.def_func[s]
                    .is_some_and(|fi| self.module.functions[fi].binding == BINDING_INTERNAL)
                    && !self.cross_refs[s]
            } else if cgu_idx == 0 {
                self.analysis.def_global[s]
                    .is_some_and(|gi| self.module.globals[gi].binding == BINDING_INTERNAL)
                    && !self.cross_refs[s]
            } else {
                false
            };
            let orig = &self.module.symbols[s];
            let name = if is_local_only
                && self.analysis.object_name_of[s].is_none()
                && orig.starts_with("rgc$")
            {
                format!("rg.elf.L{cgu_idx}.{local_id}")
            } else {
                orig.clone()
            };
            sym_remap.insert(sym, out.push_symbol_direct(name)?);
        }

        out.boundaries.reserve(needs.sigs.len());
        let mut sig_remap =
            HashMap::with_capacity_and_hasher(needs.sigs.len(), crate::fasthash::Build);
        for &sig in &needs.sigs {
            let local_id = abi::count(out.boundaries.len())?;
            out.boundaries
                .push(self.module.boundaries[sig as usize].clone());
            sig_remap.insert(sig, local_id);
        }

        out.assemblies.reserve(needs.asms.len());
        let mut asm_remap =
            HashMap::with_capacity_and_hasher(needs.asms.len(), crate::fasthash::Build);
        for &asm in &needs.asms {
            let local_id = abi::count(out.assemblies.len())?;
            out.assemblies
                .push(self.module.assemblies[asm as usize].clone());
            asm_remap.insert(asm, local_id);
        }

        emit_cgu_globals(
            self.module,
            &self.analysis,
            cgu_idx,
            &needs.syms,
            &self.cross_refs,
            &sym_remap,
            &mut out,
        )?;
        emit_cgu_functions(
            self.module,
            &self.analysis,
            cgu_idx,
            &self.owner_of,
            &needs,
            &self.cross_refs,
            &sym_remap,
            &sig_remap,
            &mut out,
        )?;

        for &sym in &needs.syms {
            let s = sym as usize;
            let local_sym = sym_remap[&sym];
            let is_owned = self.owner_of[s] == Some(cgu_idx);
            let is_cloned = needs.cloned_set.contains(&sym);
            let defined_here =
                is_owned || is_cloned || (cgu_idx == 0 && self.analysis.def_global[s].is_some());
            let range = self.analysis.fact_ranges[s].clone();
            for &(_, key, val) in &self.analysis.sorted_facts[range] {
                if defined_here || (key == FACT_LINKAGE && self.analysis.c_linkage[s]) {
                    out.facts.push((local_sym, key, val));
                }
            }
            if let Some(idx) = self.analysis.object_name_of[s] {
                out.object_names
                    .push((local_sym, self.module.object_names[idx].1.clone()));
            }
            if (is_owned || is_cloned)
                && let Some(bi) = self.analysis.body_of[s]
            {
                let remapped = remap_body(
                    &self.module.bodies[bi].1,
                    &sym_remap,
                    &sig_remap,
                    &asm_remap,
                )?;
                out.bodies.push((local_sym, remapped));
            }
        }

        Ok(out)
    }
}

fn reachable_defined_funcs(module: &RecordedModule, analysis: &Analysis) -> Vec<bool> {
    let mut live = vec![false; analysis.sym_count];
    let mut queue = VecDeque::new();
    for func in &module.functions {
        if !func.defined {
            continue;
        }
        let s = func.symbol as usize;
        if !live[s]
            && (func.binding != BINDING_INTERNAL
                || analysis.is_entry[s]
                || analysis.object_name_of[s].is_some()
                || analysis.address_taken[s])
        {
            live[s] = true;
            queue.push_back(func.symbol);
        }
    }
    while let Some(sym) = queue.pop_front() {
        let Some(bi) = analysis.body_of[sym as usize] else {
            continue;
        };
        for &target in &analysis.all_sym_refs[bi] {
            let t = target as usize;
            if analysis.def_func[t].is_some() && !live[t] {
                live[t] = true;
                queue.push_back(target);
            }
        }
    }
    live
}

struct CguAssignments {
    owner_of: Vec<Option<usize>>,
    owned_per_cgu: Vec<Vec<u32>>,
    clones_per_cgu: Vec<Vec<u32>>,
}

fn assign_cgus(
    module: &RecordedModule,
    analysis: &Analysis,
    live: &[bool],
    small: &[bool],
    n_cgu: usize,
) -> CguAssignments {
    // Cluster single-caller non-address-taken internal non-small functions with their caller.
    let mut caller_count = vec![0u32; analysis.sym_count];
    let mut unique_caller = vec![u32::MAX; analysis.sym_count];
    for &(caller, _) in &module.bodies {
        if !live[caller as usize] {
            continue;
        }
        let Some(bi) = analysis.body_of[caller as usize] else {
            continue;
        };
        for &callee in &analysis.direct_callees[bi] {
            if callee == caller || !live[callee as usize] {
                continue;
            }
            let c = callee as usize;
            caller_count[c] = caller_count[c].saturating_add(1);
            unique_caller[c] = caller;
        }
    }

    let mut parent: Vec<Option<u32>> = vec![None; analysis.sym_count];
    for func in &module.functions {
        if !func.defined {
            continue;
        }
        let s = func.symbol as usize;
        if live[s]
            && !small[s]
            && func.binding == BINDING_INTERNAL
            && !analysis.address_taken[s]
            && !analysis.is_entry[s]
            && analysis.object_name_of[s].is_none()
            && caller_count[s] == 1
        {
            let p = unique_caller[s];
            if !small[p as usize] {
                parent[s] = Some(p);
            }
        }
    }

    // Resolve cluster roots with cycle detection and cluster weight cap.
    let max_cluster_weight = (analysis.total_weight / (n_cgu * 2)).max(2_000);
    let mut cluster_members: Vec<Vec<u32>> = vec![Vec::new(); analysis.sym_count];
    let mut cluster_weight = vec![0usize; analysis.sym_count];
    for func in &module.functions {
        if !func.defined {
            continue;
        }
        let s = func.symbol as usize;
        if !live[s] || small[s] {
            continue;
        }
        let w = analysis.body_of[s].map_or(8, |bi| analysis.func_weights[bi]);
        let mut root = func.symbol;
        let mut steps = 0;
        while let Some(next) = parent[root as usize] {
            if next == func.symbol || steps >= 16 {
                root = func.symbol;
                break;
            }
            root = next;
            steps += 1;
        }
        if root != func.symbol && cluster_weight[root as usize] + w > max_cluster_weight {
            root = func.symbol;
        }
        cluster_members[root as usize].push(func.symbol);
        cluster_weight[root as usize] += w;
    }

    let mut owner_of: Vec<Option<usize>> = vec![None; analysis.sym_count];
    let mut owned_per_cgu: Vec<Vec<u32>> = vec![Vec::new(); n_cgu];
    let mut cgu_loads = vec![0usize; n_cgu];
    cgu_loads[0] = module.globals.len();

    let mut roots: Vec<(usize, u32)> = Vec::new();
    for (s, members) in cluster_members.iter().enumerate() {
        if members.is_empty() {
            continue;
        }
        let Ok(root) = u32::try_from(s) else {
            continue;
        };
        if members.iter().any(|&m| analysis.is_entry[m as usize]) {
            for &m in members {
                owner_of[m as usize] = Some(0);
                owned_per_cgu[0].push(m);
            }
            cgu_loads[0] += cluster_weight[s];
        } else {
            roots.push((cluster_weight[s], root));
        }
    }
    // Largest-processing-time-first, deterministic tie-break on symbol ID.
    roots.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (weight, root) in roots {
        let best = cgu_loads
            .iter()
            .enumerate()
            .min_by_key(|&(idx, &load)| (load, idx))
            .map_or(0, |(idx, _)| idx);
        for &m in &cluster_members[root as usize] {
            owner_of[m as usize] = Some(best);
            owned_per_cgu[best].push(m);
        }
        cgu_loads[best] += weight;
    }

    let mut clones_per_cgu = place_small_clones(module, analysis, small, &owned_per_cgu);
    ensure_external_owners(
        analysis,
        &mut owner_of,
        &mut owned_per_cgu,
        &mut clones_per_cgu,
        &mut cgu_loads,
    );
    CguAssignments {
        owner_of,
        owned_per_cgu,
        clones_per_cgu,
    }
}

fn place_small_clones(
    module: &RecordedModule,
    analysis: &Analysis,
    small: &[bool],
    owned_per_cgu: &[Vec<u32>],
) -> Vec<Vec<u32>> {
    let mut clones_per_cgu: Vec<Vec<u32>> = vec![Vec::new(); owned_per_cgu.len()];
    let mut cloned_stamp = vec![0u32; analysis.sym_count];

    for (cgu_idx, (owned, clones)) in owned_per_cgu.iter().zip(&mut clones_per_cgu).enumerate() {
        let stamp = u32::try_from(cgu_idx + 1).unwrap_or(u32::MAX);
        let mut queue = VecDeque::new();
        let mut own_insts = 0usize;
        for &sym in owned {
            if let Some(bi) = analysis.body_of[sym as usize] {
                own_insts += module.bodies[bi].1.instructions.len();
                for &callee in &analysis.direct_callees[bi] {
                    if small[callee as usize] {
                        queue.push_back((callee, 1usize));
                    }
                }
            }
        }
        let budget = (own_insts / 3).max(3_000);
        let mut spent = 0usize;
        while let Some((sym, depth)) = queue.pop_front() {
            let s = sym as usize;
            if cloned_stamp[s] == stamp {
                continue;
            }
            let Some(bi) = analysis.body_of[s] else {
                continue;
            };
            let insts = module.bodies[bi].1.instructions.len();
            if depth > MAX_CLONE_DEPTH || spent + insts > budget {
                continue;
            }
            cloned_stamp[s] = stamp;
            clones.push(sym);
            spent += insts;
            for &callee in &analysis.direct_callees[bi] {
                if small[callee as usize] && cloned_stamp[callee as usize] != stamp {
                    queue.push_back((callee, depth + 1));
                }
            }
        }
        clones.sort_unstable();
    }
    clones_per_cgu
}

/// Fixpoint: every defined function referenced by a CGU that does not locally
/// define (own or clone) it must receive a canonical owning CGU, and any
/// unowned callees of that promoted owner must likewise receive owners.
fn ensure_external_owners(
    analysis: &Analysis,
    owner_of: &mut [Option<usize>],
    owned_per_cgu: &mut [Vec<u32>],
    clones_per_cgu: &mut [Vec<u32>],
    cgu_loads: &mut [usize],
) {
    let mut first_cloner: Vec<Option<usize>> = vec![None; analysis.sym_count];
    for (cgu_idx, clones) in clones_per_cgu.iter().enumerate() {
        for &sym in clones {
            if first_cloner[sym as usize].is_none() {
                first_cloner[sym as usize] = Some(cgu_idx);
            }
        }
    }

    let mut local_stamp = vec![0u32; analysis.sym_count];
    let mut work = Vec::new();
    for (cgu_idx, (owned, clones)) in owned_per_cgu.iter().zip(clones_per_cgu.iter()).enumerate() {
        let stamp = u32::try_from(cgu_idx + 1).unwrap_or(u32::MAX);
        for &sym in owned.iter().chain(clones) {
            local_stamp[sym as usize] = stamp;
        }
        for &sym in owned.iter().chain(clones) {
            let Some(bi) = analysis.body_of[sym as usize] else {
                continue;
            };
            for &target in &analysis.all_sym_refs[bi] {
                let t = target as usize;
                if analysis.def_func[t].is_some()
                    && local_stamp[t] != stamp
                    && owner_of[t].is_none()
                {
                    work.push(target);
                }
            }
        }
    }

    while let Some(sym) = work.pop() {
        let s = sym as usize;
        if owner_of[s].is_some() {
            continue;
        }
        let best = first_cloner[s].unwrap_or_else(|| {
            cgu_loads
                .iter()
                .enumerate()
                .min_by_key(|&(idx, &load)| (load, idx))
                .map_or(0, |(idx, _)| idx)
        });
        owner_of[s] = Some(best);
        owned_per_cgu[best].push(sym);
        if let Ok(pos) = clones_per_cgu[best].binary_search(&sym) {
            clones_per_cgu[best].remove(pos);
        }
        if let Some(bi) = analysis.body_of[s] {
            cgu_loads[best] += analysis.func_weights[bi];
            for &target in &analysis.all_sym_refs[bi] {
                let t = target as usize;
                if analysis.def_func[t].is_some()
                    && owner_of[t].is_none()
                    && clones_per_cgu[best].binary_search(&target).is_err()
                {
                    work.push(target);
                }
            }
        }
    }
}

/// For every symbol, whether any CGU other than its canonical owner references
/// it without having its own local clone. Visits only per-CGU owner and clone
/// lists using a single generation-stamped marker array.
fn compute_cross_cgu_refs(
    module: &RecordedModule,
    analysis: &Analysis,
    owned_per_cgu: &[Vec<u32>],
    clones_per_cgu: &[Vec<u32>],
) -> Vec<bool> {
    let mut cross = vec![false; analysis.sym_count];
    let mut local_stamp = vec![0u32; analysis.sym_count];
    for (cgu_idx, (owned, clones)) in owned_per_cgu.iter().zip(clones_per_cgu).enumerate() {
        let stamp = u32::try_from(cgu_idx + 1).unwrap_or(u32::MAX);
        if cgu_idx == 0 {
            for &sym in &analysis.def_globals {
                local_stamp[sym as usize] = stamp;
            }
        }
        for &sym in owned.iter().chain(clones) {
            local_stamp[sym as usize] = stamp;
        }

        if cgu_idx == 0 {
            for &sym in &analysis.def_globals {
                if let Some(gi) = analysis.def_global[sym as usize] {
                    for item in &module.globals[gi].data {
                        if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS)
                            && local_stamp[item.symbol as usize] != stamp
                        {
                            cross[item.symbol as usize] = true;
                        }
                    }
                }
            }
        }
        for &sym in owned.iter().chain(clones) {
            let Some(bi) = analysis.body_of[sym as usize] else {
                continue;
            };
            for &target in &analysis.all_sym_refs[bi] {
                if local_stamp[target as usize] != stamp {
                    cross[target as usize] = true;
                }
            }
        }
    }
    cross
}

struct CguNeeds {
    cloned_set: HashSet<u32>,
    syms: Vec<u32>,
    sigs: Vec<u32>,
    asms: Vec<u32>,
}

fn collect_cgu_needs(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    owned: &[u32],
    clones: &[u32],
) -> io::Result<CguNeeds> {
    let mut cloned_set = HashSet::with_capacity_and_hasher(clones.len(), crate::fasthash::Build);
    cloned_set.extend(clones.iter().copied());

    let mut sym_set = HashSet::default();
    let mut sig_set = HashSet::default();
    let mut asm_set = HashSet::default();

    if cgu_idx == 0 {
        for &sym in &analysis.def_globals {
            sym_set.insert(sym);
            if let Some(gi) = analysis.def_global[sym as usize] {
                for item in &module.globals[gi].data {
                    if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                        sym_set.insert(item.symbol);
                    }
                }
            }
        }
    }
    for &sym in owned.iter().chain(clones) {
        let s = sym as usize;
        sym_set.insert(sym);
        if let Some(fi) = analysis.def_func[s] {
            sig_set.insert(module.functions[fi].signature);
        }
        if let Some(bi) = analysis.body_of[s] {
            for &target in &analysis.all_sym_refs[bi] {
                sym_set.insert(target);
            }
            for inst in &module.bodies[bi].1.instructions {
                if inst.op == OP_CALL && (inst.flags & CALL_SIGNATURE) != 0 {
                    let sig = u32::try_from(inst.immediate)
                        .map_err(|_| io::Error::other("invalid call signature id"))?;
                    sig_set.insert(sig);
                } else if inst.op == OP_ASM {
                    let asm = u32::try_from(inst.immediate)
                        .map_err(|_| io::Error::other("invalid assembly id"))?;
                    asm_set.insert(asm);
                }
            }
        }
    }
    let mut syms: Vec<u32> = sym_set.into_iter().collect();
    syms.sort_unstable();
    for &sym in &syms {
        let s = sym as usize;
        if let Some(fi) = analysis.def_func[s].or(analysis.decl_func[s]) {
            sig_set.insert(module.functions[fi].signature);
        }
    }
    let mut sigs: Vec<u32> = sig_set.into_iter().collect();
    sigs.sort_unstable();
    let mut asms: Vec<u32> = asm_set.into_iter().collect();
    asms.sort_unstable();

    Ok(CguNeeds {
        cloned_set,
        syms,
        sigs,
        asms,
    })
}

fn emit_cgu_globals(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    syms: &[u32],
    cross_refs: &[bool],
    sym_remap: &HashMap<u32, u32>,
    out: &mut RecordedModule,
) -> io::Result<()> {
    for &sym in syms {
        let s = sym as usize;
        let local_sym = sym_remap[&sym];
        if cgu_idx == 0
            && let Some(gi) = analysis.def_global[s]
        {
            let global = &module.globals[gi];
            let promoted = global.binding == BINDING_INTERNAL && cross_refs[s];
            let binding = if promoted {
                BINDING_DEFAULT
            } else {
                global.binding
            };
            let mut data = Vec::with_capacity(global.data.len());
            for item in &global.data {
                let mut copy = clone_data(item);
                if matches!(copy.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                    copy.symbol = *sym_remap
                        .get(&copy.symbol)
                        .ok_or_else(|| io::Error::other("missing remapped data symbol"))?;
                }
                data.push(copy);
            }
            out.globals.push(GlobalRecord {
                symbol: local_sym,
                ty: global.ty,
                binding,
                storage: global.storage,
                data,
                imported: false,
            });
            if promoted {
                out.facts
                    .push((local_sym, FACT_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(gi) = analysis.def_global[s] {
            let global = &module.globals[gi];
            out.globals.push(GlobalRecord {
                symbol: local_sym,
                ty: global.ty,
                binding: BINDING_DEFAULT,
                storage: global.storage,
                data: Vec::new(),
                imported: true,
            });
            if global.binding == BINDING_INTERNAL {
                out.facts
                    .push((local_sym, FACT_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(gi) = analysis.decl_global[s] {
            let global = &module.globals[gi];
            out.globals.push(GlobalRecord {
                symbol: local_sym,
                ty: global.ty,
                binding: global.binding,
                storage: global.storage,
                data: Vec::new(),
                imported: true,
            });
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "CGU emission passes read-only partition plan slices alongside the target module"
)]
fn emit_cgu_functions(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    owner_of: &[Option<usize>],
    needs: &CguNeeds,
    cross_refs: &[bool],
    sym_remap: &HashMap<u32, u32>,
    sig_remap: &HashMap<u32, u32>,
    out: &mut RecordedModule,
) -> io::Result<()> {
    for &sym in &needs.syms {
        let s = sym as usize;
        let local_sym = sym_remap[&sym];
        let is_owned = owner_of[s] == Some(cgu_idx);
        let is_cloned = needs.cloned_set.contains(&sym);
        if is_owned || is_cloned {
            let Some(fi) = analysis.def_func[s] else {
                continue;
            };
            let func = &module.functions[fi];
            let promoted = is_owned && func.binding == BINDING_INTERNAL && cross_refs[s];
            let binding = if is_cloned {
                BINDING_INTERNAL
            } else if promoted {
                BINDING_DEFAULT
            } else {
                func.binding
            };
            let signature = *sig_remap
                .get(&func.signature)
                .ok_or_else(|| io::Error::other("missing remapped function signature"))?;
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature,
                binding,
                defined: true,
            });
            if promoted {
                out.facts
                    .push((local_sym, FACT_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(fi) = analysis.def_func[s] {
            let func = &module.functions[fi];
            let signature = *sig_remap
                .get(&func.signature)
                .ok_or_else(|| io::Error::other("missing remapped external signature"))?;
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature,
                binding: BINDING_DEFAULT,
                defined: false,
            });
            if func.binding == BINDING_INTERNAL {
                out.facts
                    .push((local_sym, FACT_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(fi) = analysis.decl_func[s] {
            let func = &module.functions[fi];
            let signature = *sig_remap
                .get(&func.signature)
                .ok_or_else(|| io::Error::other("missing remapped declared signature"))?;
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature,
                binding: func.binding,
                defined: false,
            });
        }
    }
    Ok(())
}

fn remap_body(
    body: &BodySpec,
    sym_remap: &HashMap<u32, u32>,
    sig_remap: &HashMap<u32, u32>,
    asm_remap: &HashMap<u32, u32>,
) -> io::Result<BodySpec> {
    let mut instructions = Vec::with_capacity(body.instructions.len());
    for inst in &body.instructions {
        let mut copy = *inst;
        for val in &mut copy.ops {
            if val.kind == VALUE_SYMBOL {
                val.index = *sym_remap
                    .get(&val.index)
                    .ok_or_else(|| io::Error::other("missing remapped operand symbol"))?;
            }
        }
        if copy.op == OP_CALL && (copy.flags & CALL_SIGNATURE) != 0 {
            let old = u32::try_from(copy.immediate)
                .map_err(|_| io::Error::other("invalid call signature id"))?;
            let mapped = *sig_remap
                .get(&old)
                .ok_or_else(|| io::Error::other("missing remapped call signature"))?;
            copy.immediate = i64::from(mapped);
        } else if copy.op == OP_ASM {
            let old = u32::try_from(copy.immediate)
                .map_err(|_| io::Error::other("invalid assembly id"))?;
            let mapped = *asm_remap
                .get(&old)
                .ok_or_else(|| io::Error::other("missing remapped assembly id"))?;
            copy.immediate = i64::from(mapped);
        }
        instructions.push(copy);
    }
    let mut operands = Vec::with_capacity(body.operands.len());
    for val in &body.operands {
        let mut copy = *val;
        if copy.kind == VALUE_SYMBOL {
            copy.index = *sym_remap
                .get(&copy.index)
                .ok_or_else(|| io::Error::other("missing remapped extra operand symbol"))?;
        }
        operands.push(copy);
    }
    Ok(BodySpec {
        instructions,
        operands,
        literals: body.literals.clone(),
        slot_types: body.slot_types.clone(),
        layout: body.layout.clone(),
        facts: body.facts.iter().map(clone_fact).collect(),
        temps: body.temps,
    })
}

#[cfg(test)]
mod tests {
    use super::super::sink::{BoundaryRecord, BoundarySpec};
    use super::*;

    fn partition_all(
        module: &RecordedModule,
        target_cgus: usize,
        opt_level: u32,
    ) -> io::Result<Option<Vec<RecordedModule>>> {
        let Some(plan) = Plan::build(module, target_cgus, opt_level)? else {
            return Ok(None);
        };
        let mut cgus = Vec::with_capacity(plan.cgu_count());
        for idx in 0..plan.cgu_count() {
            cgus.push(plan.build_cgu(idx)?);
        }
        Ok(Some(cgus))
    }

    fn call_body(callee: u32, extra_nops: usize) -> BodySpec {
        let mut instructions = Vec::with_capacity(extra_nops + 2);
        for _ in 0..extra_nops {
            let mut copy = abi::instruction(1, 8);
            copy.result = 0;
            copy.ops[0] = abi::value(1, 0);
            instructions.push(copy);
        }
        let mut call = abi::instruction(OP_CALL, 0);
        call.ops[0] = abi::value(VALUE_SYMBOL, callee);
        instructions.push(call);
        instructions.push(abi::instruction(46, 0));
        BodySpec {
            instructions,
            layout: vec![0],
            temps: 1,
            ..BodySpec::default()
        }
    }

    #[test]
    fn choose_cgu_count_caps_and_respects_thresholds() {
        assert_eq!(choose_cgu_count(1, 3, 200, 50_000), 1);
        assert_eq!(choose_cgu_count(16, 0, 200, 50_000), 1);
        assert_eq!(choose_cgu_count(16, 3, 63, 50_000), 1);
        assert_eq!(choose_cgu_count(16, 3, 200, 5_999), 1);
        assert_eq!(choose_cgu_count(16, 3, 64, 6_000), 2);
        assert_eq!(choose_cgu_count(256, 3, 500, 100_000), MAX_PARTITION_CGUS);
        assert_eq!(choose_cgu_count(3, 3, 500, 100_000), 3);
    }

    #[test]
    fn promotes_cross_cgu_internal_and_clones_small_helpers() -> io::Result<()> {
        let mut m = RecordedModule::default();
        m.boundaries.push(BoundaryRecord {
            result: 0,
            parameters: Vec::new(),
            boundary: BoundarySpec::default(),
        });
        let ext_a = m.intern_symbol("rgc$crate$a")?;
        let ext_b = m.intern_symbol("rgc$crate$b")?;
        let small = m.intern_symbol("rgc$crate$internal$small")?;
        let big_shared = m.intern_symbol("rgc$crate$internal$big")?;

        // Two external entry roots calling both `small` and `big_shared`.
        for (sym, binding, body) in [
            (
                small,
                BINDING_INTERNAL,
                BodySpec {
                    instructions: vec![abi::instruction(46, 0)],
                    layout: vec![0],
                    ..BodySpec::default()
                },
            ),
            (big_shared, BINDING_INTERNAL, call_body(small, 80)),
            (ext_a, BINDING_DEFAULT, {
                let mut b = call_body(small, 20);
                let mut c = abi::instruction(OP_CALL, 0);
                c.ops[0] = abi::value(VALUE_SYMBOL, big_shared);
                b.instructions.insert(0, c);
                b
            }),
            (ext_b, BINDING_DEFAULT, {
                let mut b = call_body(small, 20);
                let mut c = abi::instruction(OP_CALL, 0);
                c.ops[0] = abi::value(VALUE_SYMBOL, big_shared);
                b.instructions.insert(0, c);
                b
            }),
        ] {
            m.functions.push(FunctionRecord {
                symbol: sym,
                signature: 0,
                binding,
                defined: true,
            });
            m.bodies.push((sym, body));
        }
        m.facts.push((small, FACT_INLINE_HINT, 1));

        let cgus = partition_all(&m, 2, 3)?.ok_or_else(|| io::Error::other("expected 2 cgus"))?;
        assert_eq!(cgus.len(), 2);

        // `big_shared` must be defined once with binding=0 + visibility=hidden,
        // and declared in the other CGU.
        let mut big_defs = 0;
        let mut big_decls = 0;
        let mut small_local_defs = 0;
        for cgu in &cgus {
            for func in &cgu.functions {
                let name = &cgu.symbols[func.symbol as usize];
                if name == "rgc$crate$internal$big" {
                    if func.defined {
                        big_defs += 1;
                        assert_eq!(func.binding, BINDING_DEFAULT);
                        assert!(cgu.facts.contains(&(
                            func.symbol,
                            FACT_VISIBILITY,
                            VISIBILITY_HIDDEN
                        )));
                    } else {
                        big_decls += 1;
                    }
                } else if func.defined && func.binding == BINDING_INTERNAL {
                    small_local_defs += 1;
                }
            }
        }
        assert_eq!(big_defs, 1);
        assert_eq!(big_decls, 1);
        // `small` should be cloned locally into both CGUs with internal binding.
        assert_eq!(small_local_defs, 2);
        Ok(())
    }

    #[test]
    fn ensure_external_owners_covers_transitive_small_chain() -> io::Result<()> {
        let mut m = RecordedModule::default();
        m.boundaries.push(BoundaryRecord {
            result: 0,
            parameters: Vec::new(),
            boundary: BoundarySpec::default(),
        });
        let ext_a = m.intern_symbol("rgc$crate$ext_a")?;
        let ext_b = m.intern_symbol("rgc$crate$ext_b")?;
        // Chain of 7 small internal helpers exceeds MAX_CLONE_DEPTH (4), so the
        // tail of the chain is not cloned and must receive canonical owners with
        // hidden visibility across the entire transitive chain.
        let mut chain = Vec::new();
        for i in 0..7 {
            chain.push(m.intern_symbol(&format!("rgc$crate$internal$s{i}"))?);
        }
        for i in 0..7 {
            let body = if i + 1 < 7 {
                call_body(chain[i + 1], 1)
            } else {
                BodySpec {
                    instructions: vec![abi::instruction(46, 0)],
                    layout: vec![0],
                    ..BodySpec::default()
                }
            };
            m.functions.push(FunctionRecord {
                symbol: chain[i],
                signature: 0,
                binding: BINDING_INTERNAL,
                defined: true,
            });
            m.bodies.push((chain[i], body));
            m.facts.push((chain[i], FACT_INLINE_HINT, 1));
        }
        for ext in [ext_a, ext_b] {
            m.functions.push(FunctionRecord {
                symbol: ext,
                signature: 0,
                binding: BINDING_DEFAULT,
                defined: true,
            });
            m.bodies.push((ext, call_body(chain[0], 40)));
        }

        let cgus = partition_all(&m, 2, 3)?.ok_or_else(|| io::Error::other("expected 2 cgus"))?;
        assert_eq!(cgus.len(), 2);
        // Every non-local declared symbol in either CGU must have a matching
        // external definition in the other CGU.
        let mut defined_ext = std::collections::HashSet::new();
        let mut declared_ext = std::collections::HashSet::new();
        for cgu in &cgus {
            for func in &cgu.functions {
                let name = cgu.symbols[func.symbol as usize].clone();
                if func.defined && func.binding == BINDING_DEFAULT {
                    defined_ext.insert(name);
                } else if !func.defined {
                    declared_ext.insert(name);
                }
            }
        }
        for name in &declared_ext {
            assert!(
                defined_ext.contains(name),
                "missing cross-CGU owner definition for {name}"
            );
        }
        assert!(defined_ext.contains("rgc$crate$internal$s4"));
        assert!(defined_ext.contains("rgc$crate$internal$s6"));
        Ok(())
    }
}
