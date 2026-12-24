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
use std::collections::VecDeque;
use std::io;

use crate::backend as abi;

use super::sink::{BodySpec, FunctionRecord, GlobalRecord, RecordedModule, clone_data, clone_fact};

const OP_CALL: u8 = 21;
const OP_ASM: u8 = 24;
const CALL_SIGNATURE_FLAG: u8 = 2;
const VALUE_SYMBOL: u8 = 3;
const DATA_ADDRESS: u32 = 1;
const DATA_UNALIGNED_ADDRESS: u32 = 3;

const BINDING_DEFAULT: u32 = 0;
const BINDING_INTERNAL: u32 = 1;
const KEY_ROLE: u32 = 10;
const KEY_LINKAGE: u32 = 11;
const KEY_FORCE_INLINE: u32 = 18;
const KEY_INLINE_HINT: u32 = 19;
const KEY_NO_INLINE: u32 = 20;
const KEY_COLD: u32 = 22;
const KEY_VISIBILITY: u32 = 33;
const VISIBILITY_HIDDEN: u32 = 2;

const AUTO_MIN_INSTS: usize = 6_000;
const AUTO_MIN_FUNCS: usize = 64;
const AUTO_TARGET_INSTS_PER_CGU: usize = 4_500;
const MAX_CLONE_DEPTH: usize = 4;

struct Analysis {
    sym_count: usize,
    def_func: Vec<Option<usize>>,
    decl_func: Vec<Option<usize>>,
    def_global: Vec<Option<usize>>,
    decl_global: Vec<Option<usize>>,
    body_of: Vec<Option<usize>>,
    has_object_name: Vec<bool>,
    fact_bits: Vec<u8>,
    c_linkage: Vec<bool>,
    is_entry: Vec<bool>,
    address_taken: Vec<bool>,
    direct_callees: Vec<Vec<u32>>,
    all_sym_refs: Vec<Vec<u32>>,
    func_weights: Vec<usize>,
    total_insts: usize,
    total_weight: usize,
}

const BIT_FORCE_INLINE: u8 = 1;
const BIT_INLINE_HINT: u8 = 2;
const BIT_NO_INLINE: u8 = 4;
const BIT_COLD: u8 = 8;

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
        for (i, global) in module.globals.iter().enumerate() {
            let s = global.symbol as usize;
            if global.imported {
                decl_global[s] = Some(i);
            } else {
                def_global[s] = Some(i);
            }
        }
        let mut body_of = vec![None; sym_count];
        for (i, &(sym, _)) in module.bodies.iter().enumerate() {
            body_of[sym as usize] = Some(i);
        }
        let mut has_object_name = vec![false; sym_count];
        for &(sym, _) in &module.object_names {
            has_object_name[sym as usize] = true;
        }
        let mut fact_bits = vec![0u8; sym_count];
        let mut c_linkage = vec![false; sym_count];
        let mut is_entry = vec![false; sym_count];
        for &(sym, key, val) in &module.facts {
            let s = sym as usize;
            if val != 0 {
                match key {
                    KEY_ROLE => is_entry[s] = true,
                    KEY_LINKAGE => c_linkage[s] = true,
                    KEY_FORCE_INLINE => fact_bits[s] |= BIT_FORCE_INLINE,
                    KEY_INLINE_HINT => fact_bits[s] |= BIT_INLINE_HINT,
                    KEY_NO_INLINE => fact_bits[s] |= BIT_NO_INLINE,
                    KEY_COLD => fact_bits[s] |= BIT_COLD,
                    _ => {}
                }
            }
        }

        let mut address_taken = vec![false; sym_count];
        for global in &module.globals {
            if !global.imported {
                for item in &global.data {
                    if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                        address_taken[item.symbol as usize] = true;
                    }
                }
            }
        }

        let mut direct_callees = vec![Vec::new(); module.bodies.len()];
        let mut all_sym_refs = vec![Vec::new(); module.bodies.len()];
        let mut func_weights = vec![0usize; module.bodies.len()];
        let mut total_insts = 0usize;
        let mut total_weight = 0usize;

        for (bi, (_, body)) in module.bodies.iter().enumerate() {
            let inst_len = body.instructions.len();
            total_insts += inst_len;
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
            body_of,
            has_object_name,
            fact_bits,
            c_linkage,
            is_entry,
            address_taken,
            direct_callees,
            all_sym_refs,
            func_weights,
            total_insts,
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
            || self.has_object_name[s]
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

/// Partition `module` into `1..=requested_cgus` self-contained CGU modules.
/// Returns `None` when the module should stay single-CGU without repacking.
pub(super) fn partition(
    module: &RecordedModule,
    requested_cgus: usize,
    opt_level: u32,
    explicit_cgu: bool,
) -> io::Result<Option<Vec<RecordedModule>>> {
    if requested_cgus <= 1 {
        return Ok(None);
    }
    let analysis = Analysis::build(module);
    let defined_count = module.bodies.len();
    if defined_count <= 1 {
        return Ok(None);
    }
    let n_cgu = if explicit_cgu {
        requested_cgus.min(defined_count)
    } else {
        if opt_level == 0 || analysis.total_insts < AUTO_MIN_INSTS || defined_count < AUTO_MIN_FUNCS
        {
            return Ok(None);
        }
        analysis
            .total_insts
            .div_ceil(AUTO_TARGET_INSTS_PER_CGU)
            .clamp(1, requested_cgus)
            .min(defined_count)
    };
    if n_cgu <= 1 {
        return Ok(None);
    }

    let live = reachable_defined_funcs(module, &analysis);
    let small: Vec<bool> = (0..analysis.sym_count)
        .map(|s| {
            opt_level > 0
                && live[s]
                && u32::try_from(s).is_ok_and(|sym| analysis.is_small_cloneable(module, sym))
        })
        .collect();

    let (owner_of, clones_per_cgu) = assign_cgus(module, &analysis, &live, &small, n_cgu);
    let mut cgus = Vec::with_capacity(n_cgu);
    let cross_refs = compute_cross_cgu_refs(module, &analysis, &owner_of, &clones_per_cgu);
    for (s, &is_cross) in cross_refs.iter().enumerate() {
        if is_cross && analysis.def_func[s].is_some() && owner_of[s].is_none() {
            return Err(io::Error::other(
                "cross-CGU function missing canonical owner",
            ));
        }
    }
    for (cgu_idx, clones) in clones_per_cgu.iter().enumerate() {
        cgus.push(build_cgu(
            module,
            &analysis,
            cgu_idx,
            &owner_of,
            clones,
            &cross_refs,
        )?);
    }
    Ok(Some(cgus))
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
                || analysis.has_object_name[s]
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

fn assign_cgus(
    module: &RecordedModule,
    analysis: &Analysis,
    live: &[bool],
    small: &[bool],
    n_cgu: usize,
) -> (Vec<Option<usize>>, Vec<Vec<u32>>) {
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
            && !analysis.has_object_name[s]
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
    let mut cgu_loads = vec![0usize; n_cgu];
    // Account for CGU 0's globals/vtables.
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
        }
        cgu_loads[best] += weight;
    }

    let mut clones_per_cgu = place_small_clones(module, analysis, small, n_cgu, &owner_of);
    ensure_external_owners(
        analysis,
        n_cgu,
        &mut owner_of,
        &mut clones_per_cgu,
        &mut cgu_loads,
    );
    (owner_of, clones_per_cgu)
}

fn place_small_clones(
    module: &RecordedModule,
    analysis: &Analysis,
    small: &[bool],
    n_cgu: usize,
    owner_of: &[Option<usize>],
) -> Vec<Vec<u32>> {
    let mut clones_per_cgu: Vec<Vec<u32>> = vec![Vec::new(); n_cgu];
    let mut cloned_in: Vec<Vec<bool>> = vec![vec![false; analysis.sym_count]; n_cgu];

    for (cgu_idx, clones) in clones_per_cgu.iter_mut().enumerate() {
        let mut queue = VecDeque::new();
        let mut own_insts = 0usize;
        for (s, owner) in owner_of.iter().enumerate() {
            if *owner == Some(cgu_idx)
                && let Some(bi) = analysis.body_of[s]
            {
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
            if cloned_in[cgu_idx][s] {
                continue;
            }
            let Some(bi) = analysis.body_of[s] else {
                continue;
            };
            let insts = module.bodies[bi].1.instructions.len();
            if depth > MAX_CLONE_DEPTH || spent + insts > budget {
                continue;
            }
            cloned_in[cgu_idx][s] = true;
            clones.push(sym);
            spent += insts;
            for &callee in &analysis.direct_callees[bi] {
                if small[callee as usize] && !cloned_in[cgu_idx][callee as usize] {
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
    n_cgu: usize,
    owner_of: &mut [Option<usize>],
    clones_per_cgu: &mut [Vec<u32>],
    cgu_loads: &mut [usize],
) {
    let mut cloned_in: Vec<Vec<bool>> = vec![vec![false; analysis.sym_count]; n_cgu];
    for (cgu_idx, clones) in clones_per_cgu.iter().enumerate() {
        for &sym in clones {
            cloned_in[cgu_idx][sym as usize] = true;
        }
    }

    let mut work = Vec::new();
    for (cgu_idx, clones) in clones_per_cgu.iter().enumerate() {
        let mut local_defs = vec![false; analysis.sym_count];
        for (s, owner) in owner_of.iter().enumerate() {
            if *owner == Some(cgu_idx) {
                local_defs[s] = true;
            }
        }
        for &cloned in clones {
            local_defs[cloned as usize] = true;
        }
        for (s, &is_local) in local_defs.iter().enumerate() {
            if !is_local {
                continue;
            }
            let Some(bi) = analysis.body_of[s] else {
                continue;
            };
            for &target in &analysis.all_sym_refs[bi] {
                let t = target as usize;
                if analysis.def_func[t].is_some() && !local_defs[t] && owner_of[t].is_none() {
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
        let best = (0..n_cgu)
            .find(|&cgu| cloned_in[cgu][s])
            .unwrap_or_else(|| {
                cgu_loads
                    .iter()
                    .enumerate()
                    .min_by_key(|&(idx, &load)| (load, idx))
                    .map_or(0, |(idx, _)| idx)
            });
        owner_of[s] = Some(best);
        clones_per_cgu[best].retain(|&x| x != sym);
        cloned_in[best][s] = false;
        if let Some(bi) = analysis.body_of[s] {
            cgu_loads[best] += analysis.func_weights[bi];
            for &target in &analysis.all_sym_refs[bi] {
                let t = target as usize;
                if analysis.def_func[t].is_some() && owner_of[t].is_none() && !cloned_in[best][t] {
                    work.push(target);
                }
            }
        }
    }
}

/// For every symbol, whether any CGU other than its canonical owner references it
/// without having its own local clone.
fn compute_cross_cgu_refs(
    module: &RecordedModule,
    analysis: &Analysis,
    owner_of: &[Option<usize>],
    clones_per_cgu: &[Vec<u32>],
) -> Vec<bool> {
    let mut cross = vec![false; analysis.sym_count];
    for (cgu_idx, clones) in clones_per_cgu.iter().enumerate() {
        let mut local_defs = vec![false; analysis.sym_count];
        if cgu_idx == 0 {
            for (s, global) in analysis.def_global.iter().enumerate() {
                if global.is_some() {
                    local_defs[s] = true;
                }
            }
        }
        for (s, owner) in owner_of.iter().enumerate() {
            if *owner == Some(cgu_idx) {
                local_defs[s] = true;
            }
        }
        for &cloned in clones {
            local_defs[cloned as usize] = true;
        }

        // Check every reference emitted by CGU `cgu_idx`.
        if cgu_idx == 0 {
            for global in &module.globals {
                if !global.imported {
                    for item in &global.data {
                        if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS)
                            && !local_defs[item.symbol as usize]
                        {
                            cross[item.symbol as usize] = true;
                        }
                    }
                }
            }
        }
        for (s, &is_local) in local_defs.iter().enumerate() {
            if !is_local {
                continue;
            }
            let Some(bi) = analysis.body_of[s] else {
                continue;
            };
            for &target in &analysis.all_sym_refs[bi] {
                if !local_defs[target as usize] {
                    cross[target as usize] = true;
                }
            }
        }
    }
    cross
}

struct CguNeeds {
    is_owned_func: Vec<bool>,
    is_cloned_func: Vec<bool>,
    syms: Vec<bool>,
    sigs: Vec<bool>,
    asms: Vec<bool>,
}

fn collect_cgu_needs(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    owner_of: &[Option<usize>],
    clones: &[u32],
) -> io::Result<CguNeeds> {
    let mut is_owned_func = vec![false; analysis.sym_count];
    let mut is_cloned_func = vec![false; analysis.sym_count];
    for (s, owner) in owner_of.iter().enumerate() {
        if *owner == Some(cgu_idx) {
            is_owned_func[s] = true;
        }
    }
    for &sym in clones {
        is_cloned_func[sym as usize] = true;
    }

    let mut syms = vec![false; analysis.sym_count];
    let mut sigs = vec![false; module.boundaries.len()];
    let mut asms = vec![false; module.assemblies.len()];

    if cgu_idx == 0 {
        for global in &module.globals {
            if !global.imported {
                syms[global.symbol as usize] = true;
                for item in &global.data {
                    if matches!(item.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                        syms[item.symbol as usize] = true;
                    }
                }
            }
        }
    }
    for s in 0..analysis.sym_count {
        if !is_owned_func[s] && !is_cloned_func[s] {
            continue;
        }
        syms[s] = true;
        if let Some(fi) = analysis.def_func[s] {
            sigs[module.functions[fi].signature as usize] = true;
        }
        if let Some(bi) = analysis.body_of[s] {
            for &target in &analysis.all_sym_refs[bi] {
                syms[target as usize] = true;
            }
            for inst in &module.bodies[bi].1.instructions {
                if inst.op == OP_CALL && (inst.flags & CALL_SIGNATURE_FLAG) != 0 {
                    let sig = usize::try_from(inst.immediate)
                        .map_err(|_| io::Error::other("invalid call signature id"))?;
                    sigs[sig] = true;
                } else if inst.op == OP_ASM {
                    let asm = usize::try_from(inst.immediate)
                        .map_err(|_| io::Error::other("invalid assembly id"))?;
                    asms[asm] = true;
                }
            }
        }
    }
    for (s, &needed) in syms.iter().enumerate() {
        if !needed || is_owned_func[s] || is_cloned_func[s] {
            continue;
        }
        if let Some(fi) = analysis.def_func[s].or(analysis.decl_func[s]) {
            sigs[module.functions[fi].signature as usize] = true;
        }
    }
    Ok(CguNeeds {
        is_owned_func,
        is_cloned_func,
        syms,
        sigs,
        asms,
    })
}

fn emit_cgu_globals(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    needs: &CguNeeds,
    cross_refs: &[bool],
    sym_remap: &[u32],
    out: &mut RecordedModule,
) {
    for (s, &needed) in needs.syms.iter().enumerate() {
        if !needed {
            continue;
        }
        let local_sym = sym_remap[s];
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
            let data = global
                .data
                .iter()
                .map(|item| {
                    let mut copy = clone_data(item);
                    if matches!(copy.kind, DATA_ADDRESS | DATA_UNALIGNED_ADDRESS) {
                        copy.symbol = sym_remap[copy.symbol as usize];
                    }
                    copy
                })
                .collect();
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
                    .push((local_sym, KEY_VISIBILITY, VISIBILITY_HIDDEN));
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
                    .push((local_sym, KEY_VISIBILITY, VISIBILITY_HIDDEN));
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
}

fn emit_cgu_functions(
    module: &RecordedModule,
    analysis: &Analysis,
    needs: &CguNeeds,
    cross_refs: &[bool],
    sym_remap: &[u32],
    sig_remap: &[u32],
    out: &mut RecordedModule,
) {
    for (s, &needed) in needs.syms.iter().enumerate() {
        if !needed {
            continue;
        }
        let local_sym = sym_remap[s];
        if needs.is_owned_func[s] || needs.is_cloned_func[s] {
            let Some(fi) = analysis.def_func[s] else {
                continue;
            };
            let func = &module.functions[fi];
            let promoted =
                needs.is_owned_func[s] && func.binding == BINDING_INTERNAL && cross_refs[s];
            let binding = if needs.is_cloned_func[s] {
                BINDING_INTERNAL
            } else if promoted {
                BINDING_DEFAULT
            } else {
                func.binding
            };
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature: sig_remap[func.signature as usize],
                binding,
                defined: true,
            });
            if promoted {
                out.facts
                    .push((local_sym, KEY_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(fi) = analysis.def_func[s] {
            let func = &module.functions[fi];
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature: sig_remap[func.signature as usize],
                binding: BINDING_DEFAULT,
                defined: false,
            });
            if func.binding == BINDING_INTERNAL {
                out.facts
                    .push((local_sym, KEY_VISIBILITY, VISIBILITY_HIDDEN));
            }
        } else if let Some(fi) = analysis.decl_func[s] {
            let func = &module.functions[fi];
            out.functions.push(FunctionRecord {
                symbol: local_sym,
                signature: sig_remap[func.signature as usize],
                binding: func.binding,
                defined: false,
            });
        }
    }
}

fn build_cgu(
    module: &RecordedModule,
    analysis: &Analysis,
    cgu_idx: usize,
    owner_of: &[Option<usize>],
    clones: &[u32],
    cross_refs: &[bool],
) -> io::Result<RecordedModule> {
    let needs = collect_cgu_needs(module, analysis, cgu_idx, owner_of, clones)?;
    let mut out = RecordedModule::default();
    let mut sym_remap = vec![u32::MAX; analysis.sym_count];
    for (s, &needed) in needs.syms.iter().enumerate() {
        if !needed {
            continue;
        }
        let local_id = abi::count(out.symbols.len())?;
        let is_local_only = if needs.is_cloned_func[s] {
            true
        } else if needs.is_owned_func[s] {
            analysis.def_func[s].is_some_and(|fi| module.functions[fi].binding == BINDING_INTERNAL)
                && !cross_refs[s]
        } else if cgu_idx == 0 {
            analysis.def_global[s].is_some_and(|gi| module.globals[gi].binding == BINDING_INTERNAL)
                && !cross_refs[s]
        } else {
            false
        };
        let orig = &module.symbols[s];
        let name = if is_local_only && !analysis.has_object_name[s] && orig.starts_with("rgc$") {
            format!("rg.elf.L{cgu_idx}.{local_id}")
        } else {
            orig.clone()
        };
        sym_remap[s] = out.push_symbol_direct(name)?;
    }

    let mut sig_remap = vec![u32::MAX; module.boundaries.len()];
    for (i, &needed) in needs.sigs.iter().enumerate() {
        if needed {
            sig_remap[i] = abi::count(out.boundaries.len())?;
            out.boundaries.push(module.boundaries[i].clone());
        }
    }
    let mut asm_remap = vec![u32::MAX; module.assemblies.len()];
    for (i, &needed) in needs.asms.iter().enumerate() {
        if needed {
            asm_remap[i] = abi::count(out.assemblies.len())?;
            out.assemblies.push(module.assemblies[i].clone());
        }
    }

    emit_cgu_globals(
        module, analysis, cgu_idx, &needs, cross_refs, &sym_remap, &mut out,
    );
    emit_cgu_functions(
        module, analysis, &needs, cross_refs, &sym_remap, &sig_remap, &mut out,
    );

    for &(sym, key, val) in &module.facts {
        let s = sym as usize;
        if !needs.syms[s] {
            continue;
        }
        let defined_here = needs.is_owned_func[s]
            || needs.is_cloned_func[s]
            || (cgu_idx == 0 && analysis.def_global[s].is_some());
        if defined_here || (key == KEY_LINKAGE && analysis.c_linkage[s]) {
            out.facts.push((sym_remap[s], key, val));
        }
    }
    for (sym, name) in &module.object_names {
        let s = *sym as usize;
        if needs.syms[s] {
            out.object_names.push((sym_remap[s], name.clone()));
        }
    }
    for (s, &needed) in needs.syms.iter().enumerate() {
        if !needed || (!needs.is_owned_func[s] && !needs.is_cloned_func[s]) {
            continue;
        }
        let Some(bi) = analysis.body_of[s] else {
            continue;
        };
        let remapped = remap_body(&module.bodies[bi].1, &sym_remap, &sig_remap, &asm_remap)?;
        out.bodies.push((sym_remap[s], remapped));
    }

    Ok(out)
}

fn remap_body(
    body: &BodySpec,
    sym_remap: &[u32],
    sig_remap: &[u32],
    asm_remap: &[u32],
) -> io::Result<BodySpec> {
    let mut instructions = Vec::with_capacity(body.instructions.len());
    for inst in &body.instructions {
        let mut copy = *inst;
        for val in &mut copy.ops {
            if val.kind == VALUE_SYMBOL {
                val.index = sym_remap[val.index as usize];
            }
        }
        if copy.op == OP_CALL && (copy.flags & CALL_SIGNATURE_FLAG) != 0 {
            let old = usize::try_from(copy.immediate)
                .map_err(|_| io::Error::other("invalid call signature id"))?;
            copy.immediate = i64::from(sig_remap[old]);
        } else if copy.op == OP_ASM {
            let old = usize::try_from(copy.immediate)
                .map_err(|_| io::Error::other("invalid assembly id"))?;
            copy.immediate = i64::from(asm_remap[old]);
        }
        instructions.push(copy);
    }
    let mut operands = Vec::with_capacity(body.operands.len());
    for val in &body.operands {
        let mut copy = *val;
        if copy.kind == VALUE_SYMBOL {
            copy.index = sym_remap[copy.index as usize];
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
        m.facts.push((small, KEY_INLINE_HINT, 1));

        let cgus = partition(&m, 2, 3, true)?.ok_or_else(|| io::Error::other("expected 2 cgus"))?;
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
                            KEY_VISIBILITY,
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
            m.facts.push((chain[i], KEY_INLINE_HINT, 1));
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

        let cgus = partition(&m, 2, 3, true)?.ok_or_else(|| io::Error::other("expected 2 cgus"))?;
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
