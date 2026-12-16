use super::{
    Checker, DeclarationReader, DefId, ExportTraits, Exports, Graph, HashMap, ImportWork, Kind,
    Missing, Result, Shape, Site, TypeEncoder, TypeId, TypedCrate, WireResult, Writer,
    declarations,
};
use crate::names::NameId;
use crate::names::metadata::wire_index;
use declarations::receivers::{Member, Owner, OwnerKind, closed_shape, inherent_head};

// Once a nominal is opened, keep only a link per method and an offset
// into the checked declaration. Lookups activate all overloads in wire
// order. A template may refer to a method by DefId without name lookup.
#[derive(Default)]
pub(super) struct Directory {
    names: HashMap<(DefId, NameId), DefId>,
    methods: HashMap<DefId, Pending>,
}

struct Pending {
    head: DefId,
    owner: DefId,
    receiver: u32,
    next: Option<DefId>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Pending>() == 16);

impl Directory {
    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub(super) fn receiver(&self, method: DefId) -> Option<DefId> {
        Some(self.methods.get(&method)?.head)
    }
}

pub(super) struct ImportedMethod {
    head: DefId,
    method: DefId,
    owner: DefId,
    receiver: Option<(TypeId, u32)>,
}

impl TypedCrate {
    pub(super) fn write_foreign_inherent_members(
        &self,
        graph: &Graph,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.0.extend(crate::names::metadata::foreign_inherent::TAG);
        out.count(traits.foreign_methods.len())?;
        for &(head, member, owner) in &traits.foreign_methods {
            exports.write_foreign_inherent_head(graph, head, out)?;
            out.word(
                exports
                    .ordinal(owner)
                    .ok_or("missing exported inherent owner")?,
            );
            out.word(
                exports
                    .ordinal(member.def)
                    .ok_or("missing exported inherent member")?,
            );
            out.byte(member.receiver.is_some().into());
            if let Some((ty, depth)) = member.receiver {
                out.word(encoder.index(&self.types, ty));
                out.word(depth);
            }
        }
        Ok(())
    }

    pub(super) fn write_source_root_members(
        &self,
        graph: &Graph,
        root: DefId,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let heads = (0..wire_index(super::super::METADATA_PRIMITIVES)?).filter_map(|ordinal| {
            graph
                .primitive_definition(ordinal)
                .map(|head| (ordinal, head))
        });
        let count: usize = heads
            .clone()
            .map(|(_, head)| {
                traits.inherent_methods.get(&head).map_or(0, Vec::len)
                    + traits.inherent_constants.get(&head).map_or(0, Vec::len)
            })
            .sum();
        if count == 0 && !traits.inherent_methods.contains_key(&root) {
            return Ok(());
        }
        self.write_inherent_methods(graph, root, traits, exports, encoder, out)?;
        if count == 0 {
            return Ok(());
        }
        out.0
            .extend(crate::names::metadata::primitive_inherent::TAG);
        out.count(count)?;
        for (ordinal, head) in heads {
            let ordinal =
                u8::try_from(ordinal).map_err(|_| "primitive ordinal exceeds one byte")?;
            for &(method, owner) in traits.inherent_methods.get(&head).into_iter().flatten() {
                out.byte(ordinal);
                out.word(
                    exports
                        .ordinal(method.def)
                        .ok_or("missing exported inherent method")?,
                );
                out.word(
                    exports
                        .ordinal(owner)
                        .ok_or("missing exported inherent owner")?,
                );
                out.byte(u8::from(method.receiver.is_some()));
                if let Some((receiver, depth)) = method.receiver {
                    out.word(encoder.index(&self.types, receiver));
                    out.byte(u8::try_from(depth).map_err(|_| "receiver depth exceeds one byte")?);
                }
            }
            for &constant in traits.inherent_constants.get(&head).into_iter().flatten() {
                out.byte(ordinal);
                out.word(
                    exports
                        .ordinal(constant)
                        .ok_or("missing exported inherent constant")?,
                );
            }
        }
        Ok(())
    }

    pub(super) fn write_inherent_methods(
        &self,
        graph: &Graph,
        head: DefId,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let methods = traits
            .inherent_methods
            .get(&head)
            .map_or(&[][..], Vec::as_slice);
        out.count(methods.len())?;
        for &(member, owner) in methods {
            exports.reference(graph, owner).write(out);
            exports.reference(graph, member.def).write(out);
            out.byte(member.receiver.is_some().into());
            if let Some((ty, depth)) = member.receiver {
                out.word(encoder.index(&self.types, ty));
                out.word(depth);
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn has_inherent_methods(&self) -> bool {
        !self.inherent.names.is_empty() || self.has_pending_methods()
    }

    pub(in crate::names::types) fn has_pending_methods(&self) -> bool {
        self.metadata_work
            .as_ref()
            .is_some_and(|work| !work.nominal_methods.is_empty())
    }

    fn index_nominal_methods(
        &mut self,
        head: DefId,
        count: usize,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let artifact = input.work.artifact(input.krate);
        input.work.nominal_methods.names.reserve(count);
        input.work.nominal_methods.methods.reserve(count);
        let mut needed = Vec::new();
        for _ in 0..count {
            let owner = input.next_identity(Kind::SelfType)?;
            let method = input.next_identity(Kind::Function)?;
            let name = self.graph.def(method).name;
            let receiver = if input.row.boolean()? {
                let start = artifact.payload_range(input.row.remaining())?.start;
                if input.row.word()? as usize >= artifact.types.len() || input.row.word()? > 128 {
                    return Err("invalid metadata inherent receiver signature");
                }
                start
            } else {
                0
            };
            let directory = &mut input.work.nominal_methods;
            let next = directory.names.insert((head, name), method);
            let entry = Pending {
                head,
                owner,
                receiver,
                next,
            };
            if directory.methods.insert(method, entry).is_some()
                || self.inherent.methods.contains_key(&method)
            {
                return Err("duplicate metadata inherent method");
            }
            if input.work.demanded.contains(method) {
                needed.push(name);
            }
        }
        // A callable in a type or constant may be visited before its receiver.
        for name in needed {
            self.load_nominal_methods(input.work, head, name, input.source)?;
        }
        Ok(())
    }

    pub(super) fn load_nominal_methods(
        &mut self,
        work: &mut ImportWork<'_>,
        head: DefId,
        name: NameId,
        source: Site,
    ) -> WireResult<()> {
        let Some(mut method) = work.nominal_methods.names.remove(&(head, name)) else {
            return Ok(());
        };
        let (krate, _) = self
            .graph
            .metadata
            .as_ref()
            .and_then(|inputs| inputs.locate(head))
            .ok_or("unknown metadata method owner")?;
        let artifact = work.artifact(krate);
        let start = work.inherent_methods.len();
        loop {
            let Pending {
                owner,
                receiver,
                next,
                ..
            } = work
                .nominal_methods
                .methods
                .remove(&method)
                .ok_or("missing pending nominal method")?;
            work.demand(owner);
            work.demand(method);
            let receiver = if receiver == 0 {
                None
            } else {
                let mut row = artifact.row(&(receiver..receiver + 8));
                let ty = work.read_type(self.graph, &mut self.typed, source, krate, &mut row)?;
                Some((ty, row.word()?))
            };
            work.inherent_methods.push(ImportedMethod {
                head,
                method,
                owner,
                receiver,
            });
            let Some(next) = next else { break };
            method = next;
        }
        work.inherent_methods[start..].reverse();
        Ok(())
    }

    pub(in crate::names::types) fn demand_inherent_member(
        &mut self,
        site: Site,
        head: DefId,
        name: crate::names::NameId,
    ) -> Result<()> {
        if self
            .metadata_work
            .as_ref()
            .is_some_and(|work| work.nominal_methods.names.contains_key(&(head, name)))
        {
            self.with_metadata_templates(site, |checker, work| {
                checker.load_nominal_methods(work, head, name, site)?;
                checker.finish_imports(work)
            })?;
        }
        if self.graph.def(head).kind == Kind::Primitive {
            self.demand_primitive_member(site, head, name)?;
        }
        let candidates = self.graph.foreign_inherent_candidates(head, name);
        if candidates
            .iter()
            .all(|entry| self.inherent.methods.contains_key(&entry.member))
        {
            return Ok(());
        }
        self.with_metadata_templates(site, |checker, work| {
            for &entry in candidates {
                if !checker.inherent.methods.contains_key(&entry.member) {
                    checker.load_foreign_inherent_member(work, entry, site)?;
                }
            }
            checker.finish_imports(work)
        })
    }

    pub(super) fn load_foreign_inherent_member(
        &mut self,
        work: &mut ImportWork<'_>,
        entry: crate::names::metadata::foreign_inherent::Entry,
        site: Site,
    ) -> WireResult<()> {
        let krate = entry.krate as usize;
        let artifact = work.artifact(krate);
        let mut row = artifact.primitive_member_row(entry.start);
        let owner = artifact.read_local_ordinal(&mut row)?;
        let method = artifact.read_local_ordinal(&mut row)?;
        work.demand(owner);
        work.demand(method);
        let receiver = if row.boolean()? {
            let ty = work.read_type(self.graph, &mut self.typed, site, krate, &mut row)?;
            Some((ty, row.word()?))
        } else {
            None
        };
        work.inherent_methods.push(ImportedMethod {
            head: entry.head,
            method,
            owner,
            receiver,
        });
        Ok(())
    }

    pub(in crate::names::types) fn demand_primitive_member(
        &mut self,
        site: Site,
        head: DefId,
        name: crate::names::NameId,
    ) -> Result<()> {
        let Some((root, start)) = self.graph.primitive_member(head, name) else {
            return Ok(());
        };
        if self.inherent.names.contains_key(&(head, name))
            || self
                .typed
                .traits
                .constants
                .as_ref()
                .is_some_and(|constants| constants.inherent(head, name).is_some())
        {
            return Ok(());
        }
        let (krate, _) = self
            .graph
            .metadata
            .as_ref()
            .ok_or(Missing("metadata table"))?
            .locate(root)
            .ok_or(Missing("metadata entry"))?;
        self.with_metadata_templates(site, |checker, work| {
            let artifact = work.artifact(krate);
            let mut row = artifact.primitive_member_row(start);
            row.byte()?;
            let member = artifact.read_local_ordinal(&mut row)?;
            work.demand(member);
            if checker.graph.def(member).kind == Kind::Const {
                work.inherent_constants.push((head, member));
            } else {
                let owner = artifact.read_local_ordinal(&mut row)?;
                work.demand(owner);
                let receiver = if row.boolean()? {
                    let ty =
                        work.read_type(checker.graph, &mut checker.typed, site, krate, &mut row)?;
                    Some((ty, u32::from(row.byte()?)))
                } else {
                    None
                };
                work.inherent_methods.push(ImportedMethod {
                    head,
                    method: member,
                    owner,
                    receiver,
                });
            }
            checker.finish_imports(work)
        })
    }

    pub(super) fn read_inherent_methods(
        &mut self,
        head: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        use crate::names::source_bindings::Role;
        let artifact = input.work.artifact(input.krate);
        let base = artifact.def(0).index();
        let length = artifact.has_source_role(Role::SliceLen, wire_index(head.index() - base)?);
        let index = length.then(|| artifact.slice_method_index()).flatten();
        let publish = if head == artifact.def(0) {
            self.graph.source_inherent_root() == Some(head)
        } else {
            !length || self.graph.role(Role::SliceLen) == Some(head)
        };
        let mut has_length = false;
        let count = input.row.count(17)?;
        // Full replay, the special slice/root frames and heads open to
        // downstream impls require the complete inventory up front.
        if artifact.is_source_provider()
            && !input.proof_regions()
            && !length
            && head != artifact.def(0)
            && !self
                .graph
                .incoherent_inherent_heads
                .as_ref()
                .is_some_and(|heads| heads.contains(&head))
        {
            return self.index_nominal_methods(head, count, input);
        }
        if index.is_some_and(|methods| methods.len() != count) {
            return Err("slice method index does not match its inherent declarations");
        }
        for _ in 0..count {
            let owner = input.next_item(Kind::SelfType)?;
            let method = input.next_item(Kind::Function)?;
            if index.is_some_and(|methods| {
                method
                    .index()
                    .checked_sub(base)
                    .and_then(|ordinal| u32::try_from(ordinal).ok())
                    .is_none_or(|ordinal| methods.binary_search(&ordinal).is_err())
            }) {
                return Err("slice method index does not match its inherent declarations");
            }
            has_length |= head == method;
            let receiver = if input.row.boolean()? {
                Some((input.ty(&mut self.typed)?, input.row.word()?))
            } else {
                None
            };
            if publish {
                input.work.inherent_methods.push(ImportedMethod {
                    head,
                    method,
                    owner,
                    receiver,
                });
            }
        }
        if index.is_some() && !has_length {
            return Err("slice length metadata is missing its inherent declaration");
        }
        Ok(())
    }

    pub(super) fn finish_inherent_methods(&mut self, work: &mut ImportWork<'_>) -> WireResult<()> {
        let mut owners = HashMap::default();
        for method in work.inherent_methods.drain(..) {
            let target = self.typed.definitions[method.owner.index()]
                .ok_or("metadata inherent method is missing its impl target")?;
            let typed = &mut self.typed;
            if inherent_head(self.graph, &typed.types, typed.types.get(target)) != Some(method.head)
            {
                return Err("metadata inherent method belongs to another receiver");
            }
            let ty = typed.definitions[method.method.index()]
                .ok_or("metadata inherent method has no callable type")?;
            let Shape::Item(_, signature, ..) = typed.types.get(ty) else {
                return Err("invalid metadata inherent method type");
            };
            let signature = typed.types.get(signature);
            let Shape::Function { parameters, .. } = signature else {
                unreachable!()
            };
            if method.head == method.method
                && (!typed.imported_const_functions.contains(&method.method)
                    || method.receiver.is_none()
                    || !declarations::receivers::valid_slice_length_signature(
                        &typed.types,
                        target,
                        signature,
                    ))
            {
                return Err("invalid metadata slice length declaration");
            }
            if let Some((receiver, depth)) = method.receiver
                && (typed.types.lists.get(parameters).first() != Some(&receiver) || depth > 128)
            {
                return Err("invalid metadata inherent receiver signature");
            }
            if self
                .inherent
                .methods
                .insert(method.method, method.owner)
                .is_some()
            {
                return Err("duplicate metadata inherent method");
            }
            let next_owner = wire_index(typed.associated.owners.len())?;
            let owner = *owners.entry(method.owner).or_insert_with(|| {
                typed.associated.owners.push(Owner {
                    self_def: method.owner,
                    kind: OwnerKind::Inherent,
                    unsafe_: false,
                });
                next_owner
            });
            typed.associated.members.push(Member {
                def: method.method,
                owner,
                receiver: method.receiver,
            });
            let definition = self.graph.def(method.method);
            if definition.access == crate::names::Access::PUBLIC {
                self.inherent
                    .names
                    .entry((method.head, definition.name))
                    .or_default()
                    .insert(method.method, closed_shape(&typed.types, target));
            }
        }
        Ok(())
    }
}
