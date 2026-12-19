use super::{
    Checker, ClosureId, DeclarationReader, DefId, Exports, Graph, HashMap, InlinePublication, Kind,
    List, Shape, Site, TypeEncoder, TypedCrate, WireResult, Writer, instances, read_signature,
    write_signature,
};
use crate::names::external::CallTrait;
use crate::names::metadata::{BodyFlavor, INLINE_ROOT};
use crate::names::types::FactResult;
use crate::source::Missing;

#[derive(Clone, Copy)]
pub(super) struct ClosureOwner {
    pub(super) declaration: DefId,
    inline: Option<Site>,
}

pub(super) type ClosureChildren = HashMap<DefId, Vec<DefId>>;

type ClosureOwners = HashMap<DefId, ClosureOwner>;
type AsyncFrames = [Option<(DefId, u32)>; 2];

impl TypedCrate {
    pub(super) fn metadata_closures(&mut self) -> FactResult<(ClosureOwners, ClosureChildren)> {
        let Some(sources) = self.closure_lexical_owners.take() else {
            return Ok((HashMap::default(), HashMap::default()));
        };
        let owners: HashMap<_, _> = self
            .functions
            .iter()
            .chain(&self.closures)
            .map(|f| (f.body, f.def))
            .chain(
                self.initializers
                    .iter()
                    .map(|initializer| (initializer.value, initializer.def)),
            )
            .collect();
        let mut records = HashMap::with_capacity_and_hasher(sources.len(), crate::fasthash::Build);
        let mut children = ClosureChildren::default();
        for closure in &self.closures {
            let id = ClosureId::from_symbol(closure.def, self.closure_count)
                .ok_or(Missing("metadata closure symbol"))?;
            let Some(&(site, inline)) = sources.get(&id) else {
                continue;
            };
            let Some(&declaration) = owners.get(&site) else {
                continue;
            };
            records.insert(
                closure.def,
                ClosureOwner {
                    declaration,
                    inline,
                },
            );
            children.entry(declaration).or_default().push(closure.def);
        }
        Ok((records, children))
    }

    pub(super) fn write_closure_declaration(
        &self,
        def: DefId,
        owner: ClosureOwner,
        (graph, inline, frames): (&Graph, &InlinePublication, Option<AsyncFrames>),
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let function = self
            .closure_body(def)
            .ok_or("metadata closure is missing its checked body")?;
        let id = ClosureId::from_symbol(def, self.closure_count)
            .ok_or("invalid metadata closure symbol")?;
        let ordinal = exports
            .ordinal(owner.declaration)
            .ok_or("metadata closure owner is missing")?;
        exports.write_closure_header(out)?;
        out.word(ordinal);
        out.word(
            owner
                .inline
                .map(|site| inline.ordinal(site))
                .transpose()?
                .unwrap_or(INLINE_ROOT),
        );
        let kind = match self.closure_kind(id).map_err(|missing| missing.0)? {
            CallTrait::Shared => 0,
            CallTrait::Mutable => 1,
            CallTrait::Once => 2,
        };
        let features = self.target_features(def);
        out.byte(kind | (u8::from(!features.is_empty()) << 2) | (u8::from(frames.is_some()) << 3));
        if !features.is_empty() {
            out.bits(features.bits());
        }
        out.word(encoder.index(&self.types, function.signature));
        let captures = self.templates.get(&def).map_or(&[][..], |template| {
            template.metadata_parameters(&self.templates)
        });
        self.write_captured_frame(graph, captures, exports, encoder, out)?;
        if let Some(frames) = frames {
            for (frame, projections) in frames.into_iter().flatten() {
                exports.reference(graph, frame).write(out);
                out.word(projections);
            }
        }
        write_signature(
            self.contracts.signatures.get(&def),
            graph,
            self,
            exports,
            encoder,
            out,
        )
    }
}

pub(super) fn publish_children(
    (graph, typed): (&Graph, &TypedCrate),
    exports: &mut Exports,
    bodies: &mut HashMap<DefId, BodyFlavor>,
    children: &[DefId],
    code: bool,
) {
    for &child in children {
        exports.reference(graph, child);
        let const_ = code && typed.is_const_closure(child);
        bodies
            .entry(child)
            .and_modify(|flavor| {
                flavor.generic |= code;
                flavor.const_ |= const_;
            })
            .or_insert(BodyFlavor {
                wraps: false,
                generic: code,
                const_,
                owner: crate::names::metadata::BodyOwner::Closure,
            });
    }
}

impl Checker<'_> {
    pub(super) fn read_closure_declaration(
        &mut self,
        def: DefId,
        flavor: BodyFlavor,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let id = ClosureId::imported(def).ok_or("metadata closure identity is out of bounds")?;
        // Admission checked the declaration and inline owners without opening the body.
        input.row.word()?;
        input.row.word()?;
        let flags = input.row.byte()?;
        let kind = match flags & !(4 | 8) {
            0 => CallTrait::Shared,
            1 => CallTrait::Mutable,
            2 => CallTrait::Once,
            _ => return Err("invalid metadata closure receiver kind"),
        };
        if flags & 4 != 0 {
            self.read_target_features(def, input)?;
            if self.typed.target_features(def).implicit_safety() {
                return Err("invalid metadata safety for a target-feature closure");
            }
        }
        let signature = input.ty(&mut self.typed)?;
        let Shape::Function { binders, .. } = self.typed.types.get(signature) else {
            return Err("invalid metadata closure signature");
        };
        let count = input.row.count(16)?;
        let captures = self.read_captured_frame(count, input)?;
        if flavor.has_code() || flags & 8 != 0 {
            self.typed
                .templates
                .insert(def, instances::Template::new(captures.into_iter()));
        }
        if flags & 8 != 0 {
            let mut read_frame = || Ok((input.next_item(Kind::AsyncBlock)?, input.row.word()?));
            let lending = (kind != CallTrait::Once)
                .then(&mut read_frame)
                .transpose()?;
            let consuming = read_frame()?;
            if lending.is_some_and(|(def, _)| def == consuming.0) {
                return Err("invalid metadata async closure frame identities");
            }
            self.typed
                .async_closures
                .get_or_insert_with(Box::default)
                .insert(id);
            self.typed
                .imported_async_closure_frames
                .get_or_insert_with(Box::default)
                .insert(id, [lending, Some(consuming)]);
        }
        if let Some(contract) = read_signature(input, &mut self.typed, def, binders)? {
            self.typed.contracts.signatures.insert(def, contract);
        }
        self.typed
            .imported_closure_kinds
            .get_or_insert_with(Box::default)
            .insert(id, kind);
        self.typed.definitions[def.index()] = Some(self.typed.types.intern(Shape::Item(
            def,
            signature,
            List::EMPTY,
            List::EMPTY,
        )));
        Ok(())
    }
}
