use crate::fasthash::HashSet;
use std::collections::BTreeMap;

use crate::lexer::Kind as Token;
use crate::source::Offset;
use crate::syntax::configuration::{ApiAttribute, NameAttribute};
use crate::syntax::items::Modifier;
use crate::token_tree::TreeId;

use super::metadata::{Reader, WireResult, Writer};
use super::source_bindings::string_value;
use super::{
    Access, DefId, Error, FileId, Graph, HashMap, Kind, ModuleId, NodeId, NonZeroU32, Result,
    ScopeFlags, Site, Syntax, Target, load,
};

mod const_groups;
mod deprecation;
mod language_features;

pub(super) const DENY_IMPL: u16 = 1 << 0;
pub(super) const PROMOTABLE: u16 = 1 << 1;
pub(super) const AS_PTR: u16 = 1 << 2;
pub(super) const COMPTIME: u16 = 1 << 3;
pub(super) const NON_EXHAUSTIVE: u16 = 1 << 4;
pub(super) const SPECIALIZATION_TRAIT: u16 = 1 << 5;
pub(super) const UNSAFE_SPECIALIZATION_MARKER: u16 = 1 << 6;
pub(super) const FINAL: u16 = 1 << 7;
pub(super) const DEFAULT: u16 = 1 << 8;
pub(super) const NEGATIVE: u16 = 1 << 9;
pub(super) const CONST_TRAIT: u16 = 1 << 10;
pub(super) const CONST_IMPL: u16 = 1 << 11;
pub(super) const NON_CONST_TRAIT_METHOD: u16 = 1 << 12;
pub(super) const RESTRICT_IMPL: u16 = 1 << 13;
pub(super) const RESERVATION_IMPL: u16 = 1 << 14;
pub(super) const FUNDAMENTAL: u16 = 1 << 15;

#[derive(Clone, Default)]
pub(super) struct Policy {
    flags: u16,
    deprecation: Deprecation,
    const_indirect: bool,
    impl_feature_bound: bool,
    impl_module: Option<ModuleId>,
    availability: Option<Availability>,
    const_availability: Option<Availability>,
}

#[derive(Clone, Default)]
struct Deprecation {
    note: Option<Box<str>>,
    future: bool,
    safe_before_2024: bool,
}

#[derive(Clone)]
struct Availability {
    unstable: bool,
    offset: Option<NonZeroU32>,
    feature: Box<str>,
    implied_by: Option<Box<str>>,
    old_name: Option<Box<str>>,
}

impl Availability {
    fn write(&self, out: &mut Writer) -> WireResult<()> {
        out.byte(self.unstable.into());
        out.string(&self.feature)?;
        out.string(self.implied_by.as_deref().unwrap_or_default())?;
        out.string(self.old_name.as_deref().unwrap_or_default())?;
        Ok(())
    }

    fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        let unstable = input.boolean()?;
        let feature = input.string()?;
        let implied_by = input.string()?;
        let old_name = input.string()?;
        if !feature_name(feature) || !implied_by.is_empty() && !feature_name(implied_by) {
            return Err("invalid metadata library feature");
        }
        Ok(Self {
            unstable,
            offset: None,
            feature: feature.into(),
            implied_by: (!implied_by.is_empty()).then(|| implied_by.into()),
            old_name: (!old_name.is_empty()).then(|| old_name.into()),
        })
    }
}

impl Policy {
    pub(super) fn unstable(&self) -> bool {
        self.availability
            .as_ref()
            .is_some_and(|availability| availability.unstable)
    }

    pub(super) fn normalize_legacy_owner(&mut self, kind: Kind) {
        if kind == Kind::SelfType {
            // Older source artifacts attached trait attributes to both the
            // trait declaration and its synthetic Self parameter.
            self.flags &= !(SPECIALIZATION_TRAIT | UNSAFE_SPECIALIZATION_MARKER);
        }
    }

    pub(super) fn validate_owner(&self, kind: Kind) -> WireResult<()> {
        if self.flags & (SPECIALIZATION_TRAIT | UNSAFE_SPECIALIZATION_MARKER) != 0
            && kind != Kind::Trait
        {
            return Err("specialization policy requires a trait declaration");
        }
        if self.flags & RESTRICT_IMPL != 0 && kind != Kind::Trait {
            return Err("implementation restriction requires a trait declaration");
        }
        if self.deprecation.safe_before_2024 && kind != Kind::Function {
            return Err("edition-dependent call safety requires a function declaration");
        }
        if self.const_indirect && kind != Kind::Function {
            return Err("indirect const stability requires a function declaration");
        }
        if self.flags & RESERVATION_IMPL != 0 && kind != Kind::SelfType {
            return Err("reservation policy requires a trait impl");
        }
        if self.flags & FUNDAMENTAL != 0
            && !matches!(kind, Kind::Trait | Kind::Struct | Kind::Constructor)
        {
            return Err("fundamental requires a trait or nominal type declaration");
        }
        if self.flags & NON_EXHAUSTIVE != 0
            && !matches!(
                kind,
                Kind::Struct | Kind::Constructor | Kind::Enum | Kind::Variant
            )
        {
            return Err("non_exhaustive requires a struct, enum, or variant");
        }
        Ok(())
    }

    pub(super) fn write(&self, out: &mut Writer) -> WireResult<()> {
        out.0.extend(self.flags.to_le_bytes());
        out.byte(self.availability.is_some().into());
        if let Some(availability) = &self.availability {
            availability.write(out)?;
        }
        out.byte(
            u8::from(self.const_availability.is_some()) | (u8::from(self.const_indirect) << 1),
        );
        if let Some(availability) = &self.const_availability {
            availability.write(out)?;
        }
        // Before 2024 a marked unsafe function remains directly callable
        // from safe code. It may also have an ordinary deprecation note.
        let deprecation = if self.deprecation.note.is_some() {
            1 + u8::from(self.deprecation.future)
        } else {
            0
        };
        out.byte(deprecation | (u8::from(self.deprecation.safe_before_2024) << 2));
        if let Some(note) = &self.deprecation.note {
            out.string(note)?;
        }
        Ok(())
    }

    pub(super) fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        let flags = u16::from_le_bytes([input.byte()?, input.byte()?]);
        let availability = input
            .boolean()?
            .then(|| Availability::read(input))
            .transpose()?;
        let const_policy = input.byte()?;
        if const_policy > 3 {
            return Err("invalid metadata const API policy");
        }
        let const_availability = (const_policy & 1 != 0)
            .then(|| Availability::read(input))
            .transpose()?;
        let policy = input.byte()?;
        let deprecation = policy & !4;
        if deprecation > 2 {
            return Err("invalid metadata deprecation policy");
        }
        Ok(Self {
            flags,
            impl_module: None,
            availability,
            const_availability,
            const_indirect: const_policy & 2 != 0,
            impl_feature_bound: false,
            deprecation: Deprecation {
                future: deprecation == 2,
                safe_before_2024: policy & 4 != 0,
                note: if deprecation != 0 {
                    Some(input.string()?.into())
                } else {
                    None
                },
            },
        })
    }

    fn record(
        &mut self,
        file: &load::File,
        kind: ApiAttribute,
        group: Option<TreeId>,
        offset: Offset,
    ) -> WireResult<()> {
        use ApiAttribute::{
            AllowConstFnUnstable, AsPtr, Comptime, ConstStable, ConstStableIndirect, ConstUnstable,
            DenyExplicitImpl, DeprecatedSafe2024, Fundamental, NonConstTraitMethod, NonExhaustive,
            Promotable, ReservationImpl, SpecializationTrait, Stable, UnsafeSpecializationMarker,
            Unstable,
        };
        let flag = match kind {
            DenyExplicitImpl => DENY_IMPL,
            Promotable => PROMOTABLE,
            AsPtr => AS_PTR,
            Comptime => COMPTIME,
            NonExhaustive if group.is_none() => NON_EXHAUSTIVE,
            NonExhaustive => return Err("non_exhaustive does not accept arguments"),
            SpecializationTrait => SPECIALIZATION_TRAIT,
            UnsafeSpecializationMarker => UNSAFE_SPECIALIZATION_MARKER,
            NonConstTraitMethod => NON_CONST_TRAIT_METHOD,
            DeprecatedSafe2024 => {
                let audit = options(file, group.ok_or("missing safety audit")?)?;
                if audit.len() != 1 || audit.get("audit_that").is_none_or(|text| text.is_empty()) {
                    return Err("expected an audit_that safety description");
                }
                self.deprecation.safe_before_2024 = true;
                return Ok(());
            }
            ReservationImpl if group.and_then(|value| string_value(file, value)).is_some() => {
                RESERVATION_IMPL
            }
            ReservationImpl => return Err("reservation policy requires a string message"),
            Fundamental if group.is_none() => FUNDAMENTAL,
            Fundamental => return Err("fundamental does not accept arguments"),
            ConstStableIndirect => {
                if group.is_some() || std::mem::replace(&mut self.const_indirect, true) {
                    return Err("indirect const stability requires a single word attribute");
                }
                return Ok(());
            }
            AllowConstFnUnstable => unreachable!("const body allowances belong to the body owner"),
            Stable | Unstable | ConstStable | ConstUnstable => {
                let mut options =
                    options(file, group.ok_or("stability attribute requires options")?)?;
                let feature = options
                    .remove("feature")
                    .filter(|value| feature_name(value))
                    .ok_or("stability attribute requires a library feature name")?;
                let unstable = matches!(kind, Unstable | ConstUnstable);
                if unstable && !options.contains_key("issue")
                    || !unstable && !options.contains_key("since")
                {
                    return Err("stability attribute lacks its required issue or release");
                }
                let implied_by = options.remove("implied_by");
                if implied_by
                    .as_ref()
                    .is_some_and(|name| !feature_name(name) || *name == feature)
                {
                    return Err("invalid implied library feature");
                }
                let marked = Availability {
                    feature,
                    unstable,
                    offset: NonZeroU32::new(offset + 1),
                    implied_by,
                    old_name: options.remove("old_name"),
                };
                let slot = if matches!(kind, ConstStable | ConstUnstable) {
                    &mut self.const_availability
                } else {
                    &mut self.availability
                };
                if slot.replace(marked).is_some() {
                    return Err("duplicate stability attribute");
                }
                return Ok(());
            }
        };
        if flag & (FUNDAMENTAL | SPECIALIZATION_TRAIT | UNSAFE_SPECIALIZATION_MARKER) != 0
            && self.flags & flag != 0
        {
            return Err("duplicate trait or type policy attribute");
        }
        self.flags |= flag;
        Ok(())
    }
}

fn options(file: &load::File, group: TreeId) -> WireResult<BTreeMap<&str, Box<str>>> {
    let mut values = BTreeMap::new();
    let mut tokens = file.arena.forest.group_contents(group);
    while let Some((_, key)) = tokens.next() {
        let key = file.source.spelling(key.span);
        if tokens.eat(&file.source, Token::Punctuation, "=") {
            let value = tokens
                .next()
                .and_then(|(id, _)| string_value(file, id))
                .ok_or("source attribute option requires a string")?;
            if values.insert(key, value).is_some() {
                return Err("duplicate source attribute option");
            }
        } else {
            // Options such as `soft` are marker words.
            if values.insert(key, "".into()).is_some() {
                return Err("duplicate source attribute option");
            }
        }
        if tokens.peek().is_some() && !tokens.eat(&file.source, Token::Punctuation, ",") {
            return Err("source attribute options require a comma");
        }
    }
    Ok(values)
}

pub(super) fn feature_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !value.as_bytes()[0].is_ascii_digit()
}

type Attribute = (ApiAttribute, Option<TreeId>, Offset);

#[derive(Default)]
struct LocalAttributes {
    policies: HashMap<Site, Vec<Attribute>>,
    deprecations: HashMap<Site, (Box<str>, bool)>,
    incoherent_owners: HashSet<Site>,
    feature_bounds: HashMap<Site, Vec<TreeId>>,
}

impl Graph {
    fn policy(&self, def: DefId) -> Option<&Policy> {
        self.imported_policies
            .get(def)
            .or_else(|| self.api_policies.get(&def))
    }

    pub(super) fn has_policies(&self) -> bool {
        !self.api_policies.is_empty() || !self.imported_policies.is_empty()
    }

    pub(super) fn validate_feature_requests(&self) -> Result {
        if self.source_options.channel == super::ReleaseChannel::Stable
            && let Some(span) = self.requested_feature_spans().first()
        {
            return Err(Error::new(
                FileId::new(0),
                span.start,
                "E0554: `#![feature]` may not be used on the stable release channel",
            ));
        }
        let unknown: Vec<_> = self
            .requested_features()
            .filter(|feature| {
                language_features::LANGUAGE_FEATURES
                    .binary_search(feature)
                    .is_err()
                    && *feature != "core_intrinsics"
            })
            .collect();
        if unknown.is_empty() {
            return Ok(());
        }
        let available: HashSet<_> = self
            .api_policies
            .values()
            .chain(self.imported_policies.values())
            .flat_map(|policy| [&policy.availability, &policy.const_availability])
            .flatten()
            .map(|availability| availability.feature.as_ref())
            .collect();
        if let Some(feature) = unknown
            .into_iter()
            .find(|feature| !available.contains(feature))
        {
            return Err(Error::new(
                FileId::new(0),
                0,
                format!(
                    "unsupported active source-core feature or undefined library feature request `{feature}`"
                ),
            ));
        }
        Ok(())
    }

    pub(super) fn collect_item_modifier(
        &mut self,
        def: DefId,
        site: Site,
        modifier: Option<Modifier>,
    ) -> Result {
        match modifier {
            Some(Modifier::ImplRestriction(path)) if self.def(def).kind == Kind::Trait => {
                self.restrict_trait_implementation(def, site, path)
            }
            Some(Modifier::Final(keyword)) => self.collect_final_function(def, site, keyword),
            _ => Ok(()),
        }
    }

    fn collect_final_function(
        &mut self,
        def: DefId,
        site: Site,
        keyword: crate::source::Span,
    ) -> Result {
        let feature = "final_associated_functions";
        if !self.requests_feature(feature)
            && !self.expansion.as_ref().is_some_and(|expansion| {
                expansion.permits_feature(site.file, keyword.start, feature)
            })
        {
            return Err(Error::new(
                site.file,
                keyword.start,
                "final method requires final_associated_functions or exact token allowance",
            ));
        }
        if !self
            .scope(self.def(def).scope)
            .flags
            .has(ScopeFlags::TRAIT_BODY)
            || !matches!(
                self.item_kind_at(site),
                Some(crate::syntax::items::ItemKind::Function { body: Some(_), .. })
            )
        {
            return Err(Error::new(
                site.file,
                keyword.start,
                "final function requires its actual trait owner and defining body",
            ));
        }
        self.api_policies.entry(def).or_default().flags |= FINAL;
        Ok(())
    }

    fn restrict_trait_implementation(&mut self, def: DefId, site: Site, path: NodeId) -> Result {
        if self.expansion.is_some() && !self.requests_feature("impl_restriction") {
            return Err(self.error(
                site,
                "trait implementation restrictions require the impl_restriction feature",
            ));
        }
        let module = self.scope(self.def(def).scope).module;
        let access = self.field_visibility(
            site.file,
            crate::syntax::items::Visibility::Restricted(path),
            module,
        )?;
        let policy = self.api_policies.entry(def).or_default();
        policy.flags |= RESTRICT_IMPL;
        policy.impl_module = access.0;
        Ok(())
    }

    pub(super) fn allows_trait_implementation(&self, trait_def: DefId, owner: DefId) -> bool {
        if let Some(policy) = self.policy(trait_def)
            && policy.flags & RESTRICT_IMPL != 0
        {
            return policy.impl_module.is_some_and(|module| {
                self.allows(
                    Access::local(module),
                    self.scope(self.def(owner).scope).module,
                )
            });
        }
        true
    }

    pub(super) fn collect_api_policy(&mut self) -> Result {
        let source = self.has_source_sysroot();
        // Negative impls carry polarity in the header even without attributes.
        let impl_headers = source || self.requests_feature("negative_impls");
        let staged = self.source_provider() || self.requests_feature("staged_api");
        let LocalAttributes {
            policies: attributes,
            deprecations,
            incoherent_owners,
            feature_bounds,
        } = self.collect_local_api_attributes(source, staged)?;
        if attributes.is_empty()
            && deprecations.is_empty()
            && feature_bounds.is_empty()
            && !impl_headers
        {
            return Ok(());
        }
        let all_declarations = staged
            || impl_headers
            || !deprecations.is_empty()
            || attributes
                .values()
                .flatten()
                .any(|(kind, ..)| matches!(kind, ApiAttribute::Fundamental));
        let (count, aggregates) = if all_declarations {
            (self.definitions.len(), &[][..])
        } else {
            (0, self.aggregate_definitions.as_slice())
        };
        for def in (0..count).map(DefId::new).chain(aggregates.iter().copied()) {
            use crate::syntax::items::ItemKind;

            let definition = self.def(def);
            let Some(site) = definition.site else {
                continue;
            };
            if matches!(definition.kind, Kind::Trait | Kind::Struct | Kind::Enum)
                && incoherent_owners.contains(&site)
            {
                self.incoherent_inherent_heads
                    .get_or_insert_with(Box::default)
                    .insert(def);
            }
            let attrs = attributes.get(&site);
            let deprecated = deprecations.get(&site);
            let inspect_header = source || (impl_headers && definition.kind == Kind::SelfType);
            if !inspect_header && attrs.is_none() && deprecated.is_none() {
                continue;
            }
            let file = self.modules.file(site.file);
            let modifier = if let Syntax::Item(item, modifier) = self.syntax(site) {
                let _ = item;
                modifier.map(|id| file.arena.items.modifiers[id.0.get() as usize - 1])
            } else {
                None
            };

            let qualifier = if definition.kind == Kind::SelfType
                && matches!(
                    self.item_kind_at(site),
                    Some(ItemKind::Impl { negative: true, .. })
                ) {
                NEGATIVE
            } else {
                0
            };
            let flag = qualifier
                | match modifier {
                    Some(Modifier::Default(_)) => DEFAULT,
                    Some(Modifier::Final(_) | Modifier::ImplRestriction(_)) | None => 0,
                };
            if attrs.is_none() && deprecated.is_none() && flag == 0 {
                continue;
            }
            let mut policy = self.api_policies.remove(&def).unwrap_or_default();
            policy.flags |= flag;
            if let Some((note, future)) = deprecated {
                policy.deprecation.note = Some(note.clone());
                policy.deprecation.future = *future;
            }
            for &(kind, group, offset) in attrs.into_iter().flatten() {
                if !staged
                    && !matches!(
                        kind,
                        ApiAttribute::NonExhaustive | ApiAttribute::Fundamental
                    )
                {
                    continue;
                }
                if matches!(kind, ApiAttribute::AllowConstFnUnstable) {
                    let mut features = self.const_body_features(site, group, offset)?;
                    let allowances = self.const_body_allowances.get_or_insert_with(Box::default);
                    if let Some(previous) = allowances.remove(&def) {
                        features.extend(previous);
                    }
                    features.sort_unstable();
                    features.dedup();
                    allowances.insert(def, features.into_boxed_slice());
                    continue;
                }
                if matches!(kind, ApiAttribute::NonExhaustive) {
                    if matches!(self.item_kind_at(site), Some(ItemKind::Union(..))) {
                        return Err(Error::new(
                            site.file,
                            offset,
                            "non_exhaustive cannot annotate a union",
                        ));
                    }
                    if !matches!(
                        definition.kind,
                        Kind::Struct | Kind::Constructor | Kind::Enum | Kind::Variant
                    ) {
                        continue;
                    }
                }
                if matches!(
                    kind,
                    ApiAttribute::SpecializationTrait | ApiAttribute::UnsafeSpecializationMarker
                ) {
                    if definition.kind == Kind::SelfType
                        && matches!(self.item_kind_at(site), Some(ItemKind::Trait { .. }))
                    {
                        continue;
                    }
                    if group.is_some() || !self.permits_policy(site, offset, "rustc_attrs") {
                        return Err(Error::new(
                            site.file,
                            offset,
                            "specialization policy requires a word attribute and rustc_attrs",
                        ));
                    }
                }
                if matches!(kind, ApiAttribute::ReservationImpl)
                    && (!self.requests_feature("rustc_attrs")
                        || definition.kind != Kind::SelfType
                        || !matches!(
                            self.item_kind_at(site),
                            Some(ItemKind::Impl {
                                trait_path: Some(_),
                                ..
                            })
                        ))
                {
                    return Err(Error::new(
                        site.file,
                        offset,
                        "reservation policy requires a trait impl and rustc_attrs",
                    ));
                }
                if matches!(kind, ApiAttribute::Fundamental) {
                    if definition.kind == Kind::SelfType
                        && matches!(self.item_kind_at(site), Some(ItemKind::Trait { .. }))
                    {
                        continue;
                    }
                    if !self.permits_policy(site, offset, "fundamental") {
                        return Err(Error::new(
                            site.file,
                            offset,
                            "fundamental requires its language feature",
                        ));
                    }
                }
                policy
                    .record(self.modules.file(site.file), kind, group, offset)
                    .map_err(|message| Error::new(site.file, offset, message))?;
                policy
                    .validate_owner(definition.kind)
                    .map_err(|message| Error::new(site.file, offset, message))?;
            }
            if let Some(feature) = policy.availability.as_ref().filter(|api| api.unstable)
                && let Some(groups) = feature_bounds.get(&site)
            {
                policy.impl_feature_bound = groups.iter().any(|&group| {
                    let mut contents = file.arena.forest.group_contents(group);
                    contents.next().is_some_and(|(_, token)| {
                        file.source.spelling(token.span) == feature.feature.as_ref()
                    }) && contents.next().is_none()
                });
            }
            self.api_policies.insert(def, policy);
        }
        if !feature_bounds.is_empty() {
            self.collect_feature_bounds(&feature_bounds)?;
        }
        if staged {
            self.collect_const_groups()?;
        }
        Ok(())
    }

    fn collect_feature_bounds(&mut self, groups: &HashMap<Site, Vec<TreeId>>) -> Result {
        // A feature clause is a premise even on a private, unannotated impl.
        // A crate-wide feature request never proves a staged caller's clause.
        for (index, definition) in self.definitions.locals() {
            let Some(site) = definition.site else {
                continue;
            };
            let Some(written) = groups.get(&site) else {
                continue;
            };
            let def = DefId::new(index);
            if self
                .policy(def)
                .and_then(|p| p.availability.as_ref())
                .is_some_and(|a| !a.unstable)
            {
                return Err(self.error(
                    site,
                    "unstable_feature_bound requires an actual regular unstable owner",
                ));
            }
            let file = self.modules.file(site.file);
            let mut names = Vec::with_capacity(written.len());
            for &group in written {
                let mut contents = file.arena.forest.group_contents(group);
                let Some((_, token)) = contents.next() else {
                    return Err(self.error(site, "expected feature name"));
                };
                let name = file.source.spelling(token.span);
                if !feature_name(name) || contents.next().is_some() {
                    return Err(self.error(site, "expected one feature name"));
                }
                names.push(Box::<str>::from(name));
            }
            self.feature_bounds.insert(def, names.into_boxed_slice());
        }
        Ok(())
    }

    fn collect_local_api_attributes(
        &mut self,
        source: bool,
        staged: bool,
    ) -> Result<LocalAttributes> {
        let rustc_attrs = source && self.requests_feature("rustc_attrs");
        let dropck = source && self.requests_feature("dropck_eyepatch");
        let mut local = LocalAttributes::default();
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(owner, attr) in &file.configuration.name_attributes {
                if let NameAttribute::MayDangle { offset, word } = attr
                    && let Some(node) = file.unwrap(owner)
                {
                    let file_id = FileId::new(index);
                    if !dropck
                        || !word
                        || !matches!(file.arena.node(node).kind,
                        Syntax::Generic(parameter) if matches!(file.arena.items.generics[parameter as usize].kind,
                            crate::syntax::items::GenericKind::Type | crate::syntax::items::GenericKind::Lifetime))
                    {
                        return Err(Error::new(
                            file_id,
                            offset,
                            "may_dangle requires dropck_eyepatch and a type or lifetime parameter",
                        ));
                    }
                    self.may_dangle_parameters
                        .get_or_insert_with(Box::default)
                        .insert(Site {
                            file: file_id,
                            node,
                        });
                }
                if rustc_attrs
                    && let NameAttribute::IncoherentInherent { owner: head } = attr
                    && let Some(node) = file.unwrap(owner)
                {
                    let site = Site {
                        file: FileId::new(index),
                        node,
                    };
                    if head {
                        local.incoherent_owners.insert(site);
                    } else {
                        self.incoherent_inherent_members
                            .get_or_insert_with(Box::default)
                            .insert(site);
                    }
                }
                if let NameAttribute::Deprecated {
                    input,
                    offset,
                    unsafe_wrapped,
                } = attr
                    && let Some(node) = file.unwrap(owner)
                {
                    let site = Site {
                        file: FileId::new(index),
                        node,
                    };
                    deprecation::record(
                        self,
                        &mut local.deprecations,
                        site,
                        offset,
                        input,
                        unsafe_wrapped,
                    )?;
                }
                if let NameAttribute::Api(kind, group, offset, wrapped) = attr
                    && file.configuration.is_active(owner)
                    && let Some(node) = file.unwrap(owner)
                {
                    let site = Site {
                        file: FileId::new(index),
                        node,
                    };
                    let policy = (kind, group, offset);
                    self.collect_policy(&mut local, site, policy, wrapped, source || staged)?;
                }
                if staged
                    && let NameAttribute::UnstableFeatureBound(group) = attr
                    && let Some(node) = file.unwrap(owner)
                {
                    let site = Site {
                        file: FileId::new(index),
                        node,
                    };
                    local.feature_bounds.entry(site).or_default().push(group);
                }
            }
        }
        Ok(local)
    }

    fn permits_policy(&self, site: Site, at: Offset, feature: &str) -> bool {
        self.requests_feature(feature)
            || self
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.permits_feature(site.file, at, feature))
    }

    // Fields and statements have syntax owners but no top-level definition.
    // Reject invalid attributes before the declaration pass loses those owners.
    fn collect_policy(
        &self,
        local: &mut LocalAttributes,
        site: Site,
        attribute: Attribute,
        wrapped: bool,
        staged: bool,
    ) -> Result {
        use crate::syntax::items::ItemKind;
        use ApiAttribute::{
            ConstStable, ConstUnstable, Fundamental, NonExhaustive, Stable, Unstable,
        };

        let (kind, _, offset) = attribute;
        let error = |message| Error::new(site.file, offset, message);
        if wrapped {
            return Err(error("library policy does not accept an unsafe wrapper"));
        }
        match kind {
            ApiAttribute::DeprecatedSafe2024
                if !self.permits_policy(site, offset, "rustc_attrs") =>
            {
                return Err(error("edition-dependent call safety requires rustc_attrs"));
            }
            Fundamental
                if !matches!(
                    self.item_kind_at(site),
                    Some(ItemKind::Trait { .. } | ItemKind::Struct(..))
                ) =>
            {
                return Err(error("fundamental requires a trait or struct declaration"));
            }
            Stable | Unstable | ConstStable | ConstUnstable => {
                let owner = self.syntax(site);
                if let Syntax::Generic(id) = owner {
                    if !staged {
                        return Err(error("library stability requires staged_api"));
                    }
                    if matches!(kind, ConstStable | ConstUnstable) {
                        return Err(error(
                            "const library stability is not supported on generic parameters",
                        ));
                    }
                    let parameter = &self.modules.file(site.file).arena.items.generics[id as usize];
                    if !matches!(parameter.kind, crate::syntax::items::GenericKind::Type)
                        || parameter.default.is_none()
                    {
                        return Err(error(
                            "library stability on a generic parameter requires a type parameter with a default",
                        ));
                    }
                }
                if matches!(owner, Syntax::Let { .. } | Syntax::Statement(..)) {
                    return Err(error("a statement cannot carry library stability"));
                }
                if owner.field().is_some() {
                    if !staged {
                        return Err(error("field stability requires staged_api"));
                    }
                    if matches!(kind, ConstStable | ConstUnstable) {
                        return Err(error("fields cannot declare const stability"));
                    }
                    if local.policies.get(&site).is_some_and(|entries| {
                        entries
                            .iter()
                            .any(|(previous, ..)| matches!(previous, Stable | Unstable))
                    }) {
                        return Err(error("duplicate stability attribute"));
                    }
                }
            }
            _ => {}
        }
        if staged || matches!(kind, NonExhaustive | Fundamental) {
            local.policies.entry(site).or_default().push(attribute);
        }
        Ok(())
    }

    fn check_declared_const_stability(&self, def: DefId, site: Site, policy: &Policy) -> Result {
        if self.def(def).access == Access::PUBLIC
            && policy
                .availability
                .as_ref()
                .is_some_and(|api| !api.unstable)
            && policy.const_availability.is_none()
            && !policy.const_indirect
            && matches!(self.item_kind_at(site),
                Some(crate::syntax::items::ItemKind::Function { qualifiers, .. }) if qualifiers.constant)
        {
            return Err(self.error(
                site,
                "public const declaration has missing const library stability attribute",
            ));
        }
        Ok(())
    }

    fn const_body_features(
        &self,
        site: Site,
        group: Option<TreeId>,
        offset: Offset,
    ) -> Result<Vec<Box<str>>> {
        use crate::syntax::items::ItemKind;
        let err = |message| Error::new(site.file, offset, message);
        if !self.requests_feature("rustc_attrs")
            || !matches!(self.item_kind_at(site),
                Some(ItemKind::Function { qualifiers, body: Some(_), .. }) if qualifiers.constant)
        {
            return Err(err(
                "const body allowance requires a const function body and rustc_attrs",
            ));
        }
        let file = self.modules.file(site.file);
        let group = group
            .filter(|id| {
                matches!(
                    file.arena.forest.nodes[*id as usize].kind,
                    crate::token_tree::TreeKind::Group(crate::token_tree::Delimiter::Paren)
                )
            })
            .ok_or_else(|| err("const body allowance requires a list of features"))?;
        let mut terms = file.arena.forest.group_contents(group);
        let mut features = Vec::new();
        while let Some((_, term)) = terms.next() {
            let name = file.source.spelling(term.span);
            if !feature_name(name)
                || terms.peek().is_some() && !terms.eat(&file.source, Token::Punctuation, ",")
            {
                return Err(err("const body allowance requires a list of features"));
            }
            features.push(Box::<str>::from(name));
        }
        Ok(features)
    }

    pub(super) fn deprecated_safe_2024(&self, def: DefId) -> bool {
        self.policy(def)
            .is_some_and(|policy| policy.deprecation.safe_before_2024)
    }

    pub(super) fn policy_flag(&self, def: DefId, flag: u16) -> bool {
        self.policy(def)
            .is_some_and(|policy| policy.flags & flag != 0)
    }

    pub(super) fn register_const_owner(&mut self, def: DefId, site: Site, kind: Kind) {
        use crate::syntax::items::ItemKind;
        let flag = match (kind, self.item_kind_at(site)) {
            (Kind::Trait, Some(ItemKind::Trait { constant: true, .. })) => CONST_TRAIT,
            (Kind::SelfType, Some(ItemKind::Impl { constant: true, .. })) => CONST_IMPL,
            _ => return,
        };
        self.api_policies.entry(def).or_default().flags |= flag;
    }

    pub(super) fn foreign_non_exhaustive(&self, def: DefId) -> bool {
        self.def(def).site.is_none() && self.policy_flag(def, NON_EXHAUSTIVE)
    }

    pub(super) fn deprecation(&self, def: DefId) -> Option<(&str, bool)> {
        let policy = self.policy(def)?;
        Some((
            policy.deprecation.note.as_deref()?,
            policy.deprecation.future,
        ))
    }

    pub(super) fn unstable_library_item(&self, def: DefId) -> bool {
        self.def(def).site.is_none() && self.unstable_api_policy(def)
    }

    pub(super) fn unstable_api_annotation(&self, def: DefId) -> Option<Offset> {
        let policy = self.policy(def)?;
        let availability = policy.availability.as_ref()?;
        availability
            .offset
            .filter(|_| availability.unstable && !policy.impl_feature_bound)
            .map(|at| at.get() - 1)
    }

    pub(super) fn unstable_api_policy(&self, def: DefId) -> bool {
        self.policy(def).is_some_and(Policy::unstable)
    }

    pub(super) fn unavailable_library_item(
        &self,
        def: DefId,
        site: Site,
        offset: Option<Offset>,
    ) -> Option<(Offset, String)> {
        let (at, feature) = self.unavailable_library_feature(def, site, offset)?;
        let kind = if self.def(def).kind == Kind::Macro {
            "macro"
        } else {
            "API"
        };
        Some((
            at,
            format!("use of unstable library {kind} requires feature `{feature}`"),
        ))
    }

    pub(super) fn unavailable_library_feature(
        &self,
        def: DefId,
        site: Site,
        offset: Option<Offset>,
    ) -> Option<(Offset, &str)> {
        if !self.has_policies() || !self.has_source_sysroot() || self.def(def).site.is_some() {
            return None;
        }
        let policy = self.policy(def)?.availability.as_ref()?;
        let feature = policy.feature.as_ref();
        if !policy.unstable || self.enabled_library_features.contains(feature) {
            return None;
        }
        let at = offset.unwrap_or_else(|| self.modules.file(site.file).span(site.node).start);
        if self.expansion.as_ref().is_some_and(|expansion| {
            expansion.permits_feature(site.file, at, feature)
                || feature == "fmt_arguments_from_str"
                    && self.names.get(self.def(def).name) == "from_str"
                    && self.same_imported_crate(
                        def,
                        crate::names::source_bindings::Role::FormatArguments,
                    )
                    && expansion.generated_format_span(site.file, at)
                || expansion
                    .language_names
                    .get(&(site.file, at))
                    .is_some_and(|&role| role.question_mark_item() && self.role(role) == Some(def))
        }) {
            return None;
        }
        Some((at, feature))
    }

    pub(super) fn unavailable_const_feature(
        &self,
        def: DefId,
        site: Site,
        body: Option<DefId>,
    ) -> Option<&str> {
        if !self.has_source_sysroot() || self.def(def).site.is_some() {
            return None;
        }
        let availability = self.policy(def)?.const_availability.as_ref()?;
        let feature = availability.feature.as_ref();
        if !availability.unstable
            || self.enabled_library_features.contains(feature)
            || self.const_body_permits(body, site, feature)
        {
            return None;
        }
        Some(feature)
    }

    // A const closure inherits recursive stability from the surrounding
    // function. An explicit feature allowance only covers its own body.
    pub(super) fn const_stable_body_can_call(
        &self,
        owner: DefId,
        body: DefId,
        def: DefId,
        site: Site,
    ) -> bool {
        if self
            .policy(owner)
            .and_then(|policy| policy.const_availability.as_ref())
            .map_or_else(
                || !self.requests_feature("staged_api"),
                |availability| availability.unstable,
            )
            || def == owner
        {
            return true;
        }
        let Some(policy) = self.policy(def).filter(|policy| !policy.const_indirect) else {
            return true;
        };
        let unstable = policy
            .const_availability
            .as_ref()
            .filter(|availability| availability.unstable);
        unstable.is_none_or(|availability| {
            self.const_body_permits(Some(body), site, &availability.feature)
        })
    }

    pub(super) fn permits_const_destruct(&self, body: Option<DefId>, site: Site) -> bool {
        self.requests_feature("const_destruct")
            || self.const_body_permits(body, site, "const_destruct")
    }

    fn const_body_permits(&self, body: Option<DefId>, site: Site, feature: &str) -> bool {
        if body
            .and_then(|def| self.const_body_allowances.as_ref()?.get(&def))
            .is_some_and(|grants| {
                grants
                    .binary_search_by(|name| name.as_ref().cmp(feature))
                    .is_ok()
            })
        {
            return true;
        }
        let at = self.modules.file(site.file).span(site.node).start;
        self.expansion
            .as_ref()
            .is_some_and(|expansion| expansion.permits_feature(site.file, at, feature))
    }

    fn same_imported_crate(&self, def: DefId, role: crate::names::source_bindings::Role) -> bool {
        let Some(metadata) = &self.metadata else {
            return false;
        };
        metadata
            .locate(def)
            .zip(self.role(role).and_then(|owner| metadata.locate(owner)))
            .is_some_and(|((krate, _), (owner, _))| krate == owner)
    }

    pub(super) fn check_api_availability(&mut self) -> Result {
        if self.metadata.is_none() || !self.has_policies() {
            return Ok(());
        }
        let mut features: HashSet<_> = self.requested_features().collect();
        let mut implications = HashMap::default();
        let mut renamed = Vec::new();
        let legacy = self
            .api_policies
            .iter()
            .filter_map(|(&def, policy)| self.def(def).site.is_none().then_some(policy));
        for policy in legacy.chain(self.imported_policies.values()) {
            for availability in [&policy.availability, &policy.const_availability]
                .into_iter()
                .flatten()
            {
                if let Some(earlier) = availability
                    .old_name
                    .as_deref()
                    .filter(|name| features.contains(name))
                {
                    renamed.push((earlier, availability.feature.as_ref()));
                }
                if let Some(parent) = availability.implied_by.as_deref() {
                    implications
                        .entry(parent)
                        .or_insert_with(Vec::new)
                        .push(availability.feature.as_ref());
                }
            }
        }
        if let Some((old, new)) = renamed.into_iter().min() {
            return Err(Error::new(
                FileId::new(0),
                0,
                format!("library feature `{old}` has been renamed to `{new}`"),
            ));
        }
        let mut pending: Vec<_> = features.iter().copied().collect();
        while let Some(name) = pending.pop() {
            if let Some(children) = implications.get(name) {
                pending.extend(
                    children
                        .iter()
                        .copied()
                        .filter(|child| features.insert(child)),
                );
            }
        }
        self.enabled_library_features = features.into_iter().map(Into::into).collect();
        let reexports = self.unstable_reexports();
        let prefixes = std::mem::take(&mut self.library_prefixes)
            .into_iter()
            .map(|(site, def)| (site, None, def));
        let expansion = self
            .expansion
            .as_ref()
            .ok_or(crate::source::Missing("API expansion state"))?;
        let names = self
            .references
            .iter()
            .filter_map(|reference| match reference.target {
                Target::Def(def) => Some((reference.site, None, def)),
                _ => None,
            });
        let macros = expansion
            .macro_uses(self)
            .map(|(site, at, def)| (site, Some(at), def));
        let imports = self
            .imports
            .iter()
            .flat_map(super::imports::Import::resolved_targets)
            .map(|(site, def)| (site, None, def));
        for (site, macro_offset, def) in prefixes.chain(names).chain(macros).chain(imports) {
            if let Some((at, message)) = self.unavailable_library_item(def, site, macro_offset) {
                if reexports.contains(&site) {
                    continue;
                }
                return Err(Error::new(site.file, at, message));
            }
        }
        Ok(())
    }

    fn unstable_reexports(&self) -> HashSet<Site> {
        use crate::syntax::items::ItemKind;

        if !self.requests_feature("staged_api") {
            return HashSet::default();
        }

        let mut use_attributes = Vec::new();
        for (index, file) in self.modules.files.iter().enumerate() {
            let id = FileId::new(index);
            for &(node, attribute) in &file.configuration.name_attributes {
                if let NameAttribute::Api(
                    kind @ (ApiAttribute::Stable | ApiAttribute::Unstable),
                    Some(_),
                    ..,
                ) = attribute
                    && let Some(node) = file.unwrap(node)
                    && matches!(
                        self.item_kind_at(Site { file: id, node }),
                        Some(ItemKind::Use(_))
                    )
                {
                    use_attributes.push((
                        id,
                        file.span(node),
                        matches!(kind, ApiAttribute::Unstable),
                    ));
                }
            }
        }
        use_attributes.sort_unstable_by_key(|&(file, span, _)| (file, span.start));
        let mut inherited = Vec::with_capacity(self.modules.records.len());
        for module in &self.modules.records {
            let instability = module
                .definition
                .and_then(|def| self.api_policies.get(&def))
                .and_then(|policy| policy.availability.as_ref())
                .map(|policy| policy.unstable);
            inherited.push(instability.unwrap_or_else(|| {
                module
                    .parent
                    .is_some_and(|parent| inherited[parent.index()])
            }));
        }
        self.imports
            .iter()
            .filter_map(|import| {
                let (site, module) = import.site_and_module(self);
                let at = self.modules.file(site.file).span(site.node).start;
                let index = use_attributes
                    .partition_point(|&(file, span, _)| (file, span.start) <= (site.file, at));
                let instability =
                    use_attributes[..index]
                        .last()
                        .and_then(|&(file, span, unstable)| {
                            (file == site.file && at < span.end).then_some(unstable)
                        });
                instability
                    .unwrap_or(inherited[module.index()])
                    .then_some(site)
            })
            .collect()
    }
}
