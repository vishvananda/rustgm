//! Pointer guarantees at Rust call boundaries. Do not infer exclusivity
//! for pinned values, unresolved fields or foreign calls.
use super::{Lower, Shape, TypeId};

use crate::fasthash::HashSet;
use crate::names::DefId;
use crate::names::types::{Graph, TypedCrate};

impl TypedCrate {
    pub(in crate::names::types::ir) fn unpin_exclusions(
        &self,
        graph: &Graph,
    ) -> (Option<Box<HashSet<DefId>>>, bool) {
        let mut set = HashSet::default();
        let mut blanket = false;
        if let Some(cell) = graph.role(crate::names::source_bindings::Role::UnsafeCell) {
            set.insert(cell);
        }
        if let Some(unsafe_pinned) = graph.role(crate::names::source_bindings::Role::UnsafePinned) {
            set.insert(unsafe_pinned);
        }
        if let Some(unpin) = graph.auto_marker_definition(crate::names::external::AutoMarker::Unpin)
        {
            // The trait checker loads imported bodies on demand. Taking
            // a pointer never has to ask for Unpin, so also consult the
            // metadata index for negative headers that stayed unloaded.
            if let Some(inputs) = &graph.metadata {
                for header in inputs.impl_candidates(unpin, None)[0] {
                    if graph.policy_flag(header.owner, crate::names::api_policy::NEGATIVE) {
                        if let crate::names::metadata::ImplHead::Nominal(def) = header.head {
                            set.insert(def);
                        } else {
                            blanket = true;
                        }
                    }
                }
            }
            for implementation in &self.traits.implementations {
                if implementation.application.definition == unpin
                    && graph.policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
                {
                    if let Shape::Aggregate(def, ..) =
                        self.types.get(implementation.application.subject)
                    {
                        set.insert(def);
                    } else {
                        blanket = true;
                    }
                }
            }
        }
        ((!set.is_empty()).then(|| Box::new(set)), blanket)
    }
}

impl Lower<'_> {
    pub(super) fn rust_pointer_facts(&mut self, param: TypeId, index: u32) {
        let types = &self.source.types;
        let revealed = types.revealed(param).unwrap_or(param);
        let bytes = if self.indirect(param) {
            let size = self.object_layout(param).map_or(0, |layout| layout.size);
            if size != 0 {
                self.program.param_noalias.insert(index);
            }
            size
        } else if let Shape::Reference(mutable, _, target) = types.get(revealed)
            && !self.wide_pointer(revealed)
            && self.is_unpin_noalias(target)
        {
            // A pinned or interior-mutable referent need not support
            // speculative reads of all its bytes on entry.
            let size = self.layouts.get(target).map_or(0, |layout| layout.size);
            if mutable && size != 0 {
                self.program.param_noalias.insert(index);
            }
            size
        } else {
            0
        };
        if bytes != 0 {
            self.program.param_object_bytes.insert(index, bytes);
        }
    }

    fn is_unpin_noalias(&mut self, root: TypeId) -> bool {
        if self.source.unpin_negative_blanket {
            return false;
        }
        self.is_unpin_noalias_depth(root, 0)
    }

    fn is_unpin_noalias_depth(&mut self, ty: TypeId, depth: u8) -> bool {
        if depth > 32 {
            return false;
        }
        if let Some(&known) = self.unpin_noalias.get(&ty) {
            return known;
        }
        let types = &self.source.types;
        let resolved = types.revealed(ty).unwrap_or(ty);
        let ok = match types.get(resolved) {
            Shape::Primitive(_)
            | Shape::Pointer(..)
            | Shape::Reference(..)
            | Shape::Function { .. }
            | Shape::Never => true,
            Shape::Pattern(base, _) => self.is_unpin_noalias_depth(base, depth + 1),
            Shape::Array(element, _) | Shape::Slice(element) => {
                self.is_unpin_noalias_depth(element, depth + 1)
            }
            Shape::Tuple(fields) => {
                let count = types.lists.get(fields).len();
                let mut all_ok = true;
                for i in 0..count {
                    let field = self.source.types.lists.get(fields)[i];
                    if !self.is_unpin_noalias_depth(field, depth + 1) {
                        all_ok = false;
                        break;
                    }
                }
                all_ok
            }
            Shape::Aggregate(def, nominal, _, args) => {
                if self
                    .source
                    .unpin_negative
                    .as_ref()
                    .is_some_and(|set| set.contains(&def))
                {
                    false
                } else if self.source.aggregates.phantom_data == Some(def) {
                    if let Some(crate::names::types::declarations::generics::Argument::Type(
                        payload,
                    )) = types.arguments.get(args).first().copied()
                    {
                        payload
                            .concrete()
                            .is_some_and(|inner| self.is_unpin_noalias_depth(inner, depth + 1))
                    } else {
                        true
                    }
                } else {
                    let decl = &self.source.aggregates.nominals[nominal as usize];
                    if decl.projected_fields && !self.source.aggregates.has_applied_fields(resolved)
                    {
                        false
                    } else {
                        let variants = decl.variants.clone();
                        let mut all_ok = true;
                        'variants: for variant in variants {
                            let fields = self.source.aggregates.variants[variant as usize]
                                .fields
                                .clone();
                            for field in fields {
                                let field_ty = self.source.aggregates.field_type(resolved, field);
                                if !self.is_unpin_noalias_depth(field_ty, depth + 1) {
                                    all_ok = false;
                                    break 'variants;
                                }
                            }
                        }
                        all_ok
                    }
                }
            }
            _ => false,
        };
        self.unpin_noalias.insert(ty, ok);
        ok
    }
}
