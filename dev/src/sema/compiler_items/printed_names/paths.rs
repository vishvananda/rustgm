//! Declaration paths as rustc 1.98.0's `type_name` prints them, after its
//! `default_print_def_path` and `default_print_impl_path`.
//!
//! A declaration is its parent's path and its name; a module's parent is the
//! crate root, and a declaration in a body follows its enclosing function,
//! constant or static, printed without arguments. Only the arguments of a
//! declaration's own parameters follow its name, each lifetime erased to
//! `'_`, and trailing arguments equal to their defaults are left out.
//!
//! A member's parent is its trait or impl. With arguments, a trait member is
//! `<Self as Trait<..>>::member`. An impl in the module (or body) of its self
//! type's characteristic declaration or of its trait is `<Self as Trait<..>>`,
//! or a plain nominal or scalar self type, or `<Self>`; any other impl is its
//! parent's path and `<impl Trait<..> for Self>`. A function item never names
//! a trait implementation's member: rustc names the trait's member there, so
//! such an item prints the trait form, whereas a closure in that member
//! prints the impl. A closure is its owner's instance and one `{{closure}}`
//! for each closure it is nested in and for itself, and a constructor is its
//! nominal or variant with `{{constructor}}`.
use super::{
    enclosing::Parent,
    printer::{Binding, Printer},
};
use crate::{
    resolve::{
        model::{DefId, DefKind, Definition, Namespace},
        package::ModuleId,
    },
    sema::associated::{Owner, OwnerId, OwnerKind},
    types::{
        GenericArgs, ItemId, Kind, RegionId, TypeId,
        arguments::{Argument, ConstKind},
        closure::ClosureId,
        parameters::ParameterId,
    },
};

/// Declaration paths nest no deeper than this.
const DEPTH: u16 = 256;

/// A declaration instance's closed arguments: every parameter in scope,
/// its parents' first, and the arguments of its own parameters.
pub(super) struct Instantiation {
    bindings: Vec<(ParameterId, Binding)>,
    own: Vec<Argument>,
}

/// How a member was named, which decides its trait implementation's form.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// A function item names a trait implementation's member through its trait.
    Value,
    /// A closure's owner or a nested declaration's parent is the member itself.
    Item,
}

/// A trait and the arguments of its own parameters, without `Self`.
struct TraitRef {
    definition: DefId,
    arguments: Vec<Argument>,
}

impl<'a> Printer<'a> {
    /// A source declaration of this session.
    pub(super) fn definition(&self, id: DefId) -> Result<&'a Definition, &'static str> {
        let report: &'a crate::resolve::expansion::Report = self.report;
        let imported = self
            .facts
            .crates
            .as_deref()
            .and_then(crate::sema::crates::Linkage::origin_catalog)
            .map(|catalog| catalog.declaration_if_imported(id))
            .transpose()?
            .flatten();
        if imported.is_some() {
            return Err("type name of another crate's declaration is not implemented");
        }
        report
            .resolution
            .definitions
            .get(id.0 as usize)
            .ok_or("type name has an unknown declaration")
    }
    /// The crate and each module from the crate root down.
    pub(super) fn module_path(&mut self, module: ModuleId) -> Result<(), &'static str> {
        let report = self.report;
        let names = &report.package.names;
        let modules = &report.package.modules;
        let mut current = modules
            .get(module.0 as usize)
            .ok_or("type name declaration has no actual module")?;
        let krate = current.krate;
        let crate_name = if krate == crate::resolve::guests::CrateSlot::HOST {
            report.package.crate_name.as_str()
        } else {
            let member = report
                .package
                .crate_members()
                .get(krate.0 as usize)
                .ok_or("type name declaration has no actual crate")?;
            names.get(member.name)
        };
        let mut segments = Vec::new();
        while let Some(parent) = current.parent {
            segments.push(names.get(current.name));
            current = modules
                .get(parent.0 as usize)
                .ok_or("type name declaration has no actual module")?;
            if current.krate != krate {
                return Err("type name module path crossed its declaring crate");
            }
        }
        if segments.iter().any(|segment| segment.starts_with("r#")) {
            return Err("type name of a raw identifier path is not implemented");
        }
        self.push(crate_name)?;
        for segment in segments.iter().rev() {
            self.push("::")?;
            self.push(segment)?;
        }
        Ok(())
    }
    fn segment(&mut self, definition: &Definition) -> Result<(), &'static str> {
        let name = self.report.package.names.get(definition.name);
        if name.starts_with("r#") {
            return Err("type name of a raw identifier path is not implemented");
        }
        self.push("::")?;
        self.push(name)
    }
    /// A declaration's path, with its own arguments when it has an instance.
    pub(super) fn path(
        &mut self,
        id: DefId,
        instance: Option<(&Instantiation, Role)>,
    ) -> Result<(), &'static str> {
        self.depth = self
            .depth
            .checked_add(1)
            .filter(|&depth| depth <= DEPTH)
            .ok_or("type name declaration path exceeds its nesting budget")?;
        let printed = self.nested_path(id, instance);
        self.depth = self.depth.saturating_sub(1);
        printed
    }
    fn nested_path(
        &mut self,
        id: DefId,
        instance: Option<(&Instantiation, Role)>,
    ) -> Result<(), &'static str> {
        let definition = self.definition(id)?;
        if !matches!(
            definition.kind,
            DefKind::Function
                | DefKind::Const
                | DefKind::Static
                | DefKind::Struct
                | DefKind::Enum
                | DefKind::Trait
                | DefKind::ForeignType
        ) {
            return Err("type name of this kind of declaration is not implemented");
        }
        match self.parent(id, definition)? {
            Parent::Module(module) => self.module_path(module)?,
            Parent::Item(item) => self.path(item, None)?,
            Parent::Associated(owner) => self.member_parent(owner, instance)?,
        }
        if self.report.resolution.foreign_owners.contains_key(&id) {
            self.push("::{{extern}}")?;
        }
        self.segment(definition)?;
        match instance {
            Some((instance, _)) if !instance.own.is_empty() => {
                self.push("<")?;
                self.separated(instance.own.iter().copied())?;
                self.push(">")
            }
            _ => Ok(()),
        }
    }
    /// The parameters in scope of `id`'s instance and their arguments.
    fn instantiation(
        &self,
        id: DefId,
        parameters: &[ParameterId],
        arguments: &[Argument],
    ) -> Result<Instantiation, &'static str> {
        if parameters.len() != arguments.len()
            || arguments
                .iter()
                .any(|argument| matches!(argument, Argument::Lifetime(_)))
        {
            return Err("type name instance arguments differ from their declaration's parameters");
        }
        let lifetimes = self
            .facts
            .lifetimes
            .functions
            .get(&id)
            .map_or(0, |regions| regions.early.len());
        let mut own = vec![Argument::Lifetime(RegionId::ERASED); lifetimes];
        let mut bindings = Vec::with_capacity(parameters.len());
        for (&parameter, &argument) in parameters.iter().zip(arguments) {
            let declared = self
                .facts
                .types
                .parameter(parameter)
                .ok_or("type name instance has an unknown parameter")?;
            if declared.owner == ItemId(id.0) {
                own.push(argument);
            }
            bindings.push((parameter, Binding::Argument(argument)));
        }
        Ok(Instantiation { bindings, own })
    }
    fn arguments(&self, arguments: GenericArgs) -> Result<Vec<Argument>, &'static str> {
        Ok(self
            .facts
            .types
            .arguments(arguments)
            .ok_or("type name has invalid generic arguments")?
            .collect())
    }
    pub(super) fn nominal(
        &mut self,
        item: ItemId,
        arguments: GenericArgs,
    ) -> Result<(), &'static str> {
        let id = DefId(item.0);
        if !matches!(self.definition(id)?.kind, DefKind::Struct | DefKind::Enum) {
            return Err("type name of this kind of nominal type is not implemented");
        }
        let arguments = self.arguments(arguments)?;
        self.path(id, None)?;
        self.declared(id, &arguments, None)
    }
    pub(super) fn function_item(
        &mut self,
        item: ItemId,
        arguments: GenericArgs,
    ) -> Result<(), &'static str> {
        let id = DefId(item.0);
        let arguments = self.arguments(arguments)?;
        let definition = self.definition(id)?;
        match definition.kind {
            DefKind::Constructor => self.struct_constructor(definition, &arguments),
            DefKind::Variant => self.variant_constructor(definition, &arguments),
            DefKind::Function => {
                // Early lifetime arguments precede the type and const ones.
                let lifetimes = arguments
                    .iter()
                    .take_while(|argument| matches!(argument, Argument::Lifetime(_)))
                    .count();
                let parameters =
                    crate::sema::closures::actual::defining_parameters(self.facts, id)?;
                let instance = self.instantiation(id, &parameters, &arguments[lifetimes..])?;
                self.path(id, Some((&instance, Role::Value)))
            }
            _ => Err("type name of this kind of function item is not implemented"),
        }
    }
    fn struct_constructor(
        &mut self,
        definition: &Definition,
        arguments: &[Argument],
    ) -> Result<(), &'static str> {
        let resolution = &self.report.resolution;
        let module = resolution
            .scopes
            .get(definition.scope.0 as usize)
            .ok_or("type name declaration has no actual scope")?
            .module;
        let node = definition
            .node
            .ok_or("type name constructor has no declaration")?;
        let nominal = *resolution
            .item_definitions
            .get(&(module, node.node, Namespace::Type))
            .ok_or("type name constructor has no nominal declaration")?;
        if self.definition(nominal)?.kind != DefKind::Struct {
            return Err("type name constructor has no struct declaration");
        }
        self.path(nominal, None)?;
        self.declared(nominal, arguments, None)?;
        self.push("::{{constructor}}")
    }
    fn variant_constructor(
        &mut self,
        definition: &Definition,
        arguments: &[Argument],
    ) -> Result<(), &'static str> {
        let enumeration = self
            .report
            .resolution
            .scopes
            .get(definition.scope.0 as usize)
            .and_then(crate::resolve::model::Scope::nominal_self)
            .ok_or("type name variant has no enum declaration")?;
        if self.definition(enumeration)?.kind != DefKind::Enum {
            return Err("type name variant has no enum declaration");
        }
        self.path(enumeration, None)?;
        self.declared(enumeration, arguments, None)?;
        self.segment(definition)?;
        self.push("::{{constructor}}")
    }
    /// The owner's instance and one `{{closure}}` per closure from the owner's
    /// body down to this one. The inherited lifetimes are not arguments.
    pub(super) fn closure(
        &mut self,
        identity: ClosureId,
        arguments: GenericArgs,
    ) -> Result<(), &'static str> {
        let facts = self.facts;
        let body = *facts
            .closures
            .identity(identity)
            .ok_or("type name closure has no body")?;
        if facts
            .closures
            .origin(identity)
            .and_then(crate::resolve::body_origin::BodyOrigin::source)
            .is_none()
        {
            return Err("type name of another crate's closure is not implemented");
        }
        let owner = body
            .owner()
            .ok_or("type name of a closure outside a declaration is not implemented")?;
        let depth = self.closure_depth(&body, owner)?;
        let arguments = self.arguments(arguments)?;
        let inputs = arguments
            .get(body.inherited as usize..)
            .ok_or("type name closure lost its inherited lifetimes")?;
        let parameters = crate::sema::closures::actual::defining_parameters(facts, owner)?;
        let instance = self.instantiation(owner, &parameters, inputs)?;
        self.path(owner, Some((&instance, Role::Item)))?;
        for _ in 0..depth {
            self.push("::{{closure}}")?;
        }
        Ok(())
    }
    /// A member's trait or impl, in the form the member's instance selects.
    fn member_parent(
        &mut self,
        owner: OwnerId,
        instance: Option<(&Instantiation, Role)>,
    ) -> Result<(), &'static str> {
        let facts = self.facts;
        let owner = *facts
            .associated
            .get(owner)
            .ok_or("type name member has no associated owner")?;
        match owner.kind {
            OwnerKind::Trait { definition, .. } => {
                let Some((instance, _)) = instance else {
                    return self.path(definition, None);
                };
                let self_type = facts
                    .associated
                    .schema(definition)
                    .ok_or("type name trait has no Self schema")?
                    .self_type;
                let reference = TraitRef {
                    definition,
                    arguments: self.parameters(definition),
                };
                self.with_bindings(instance.bindings.clone(), |printer| {
                    printer.qualified(self_type, Some(&reference))
                })
            }
            OwnerKind::Impl { trait_type, .. } => {
                let (self_type, reference) = self.implementation(&owner, trait_type.is_some())?;
                let bindings =
                    instance.map_or_else(Vec::new, |(instance, _)| instance.bindings.clone());
                let value = matches!(instance, Some((_, Role::Value)));
                self.with_bindings(bindings, |printer| match (reference, value) {
                    (Some(reference), true) => printer.qualified(self_type, Some(&reference)),
                    (reference, _) => {
                        printer.implementation_path(&owner, self_type, reference.as_ref())
                    }
                })
            }
            OwnerKind::ImportedImpl(_) | OwnerKind::ImportedInherent(_) => {
                Err("type name of an imported implementation's member is not implemented")
            }
        }
    }
    /// The templates of a declaration's own parameters, in declaration order.
    fn parameters(&self, owner: DefId) -> Vec<Argument> {
        self.facts
            .generics
            .parameters
            .get(&owner)
            .map_or_else(Vec::new, |parameters| {
                parameters
                    .iter()
                    .map(|parameter| parameter.argument)
                    .collect()
            })
    }
    /// An impl's self type and trait, as templates of the impl's parameters.
    fn implementation(
        &self,
        owner: &Owner,
        trait_implementation: bool,
    ) -> Result<(TypeId, Option<TraitRef>), &'static str> {
        let facts = self.facts;
        if !trait_implementation {
            let self_type = facts
                .associated
                .schema(owner.self_definition)
                .ok_or("type name implementation has no self type")?
                .self_type;
            return Ok((self_type, None));
        }
        let header = facts
            .generics
            .implementations
            .as_deref()
            .and_then(|registry| registry.header(owner.self_definition))
            .ok_or("type name implementation header is pending")?;
        let (application, _) = header
            .predicate
            .bound
            .trait_parts()
            .ok_or("type name of a built-in trait implementation is not implemented")?;
        let application = facts
            .types
            .trait_application(application)
            .ok_or("type name implementation has an invalid trait")?;
        let reference = TraitRef {
            definition: DefId(application.item.0),
            arguments: self.arguments(application.arguments)?,
        };
        Ok((header.predicate.ty, Some(reference)))
    }
    /// `<Self as Trait<..>>`, or `<Self>` without a trait.
    fn qualified(
        &mut self,
        self_type: TypeId,
        reference: Option<&TraitRef>,
    ) -> Result<(), &'static str> {
        self.push("<")?;
        self.ty(self_type)?;
        if let Some(reference) = reference {
            self.push(" as ")?;
            self.trait_reference(reference, self_type)?;
        }
        self.push(">")
    }
    fn trait_reference(
        &mut self,
        reference: &TraitRef,
        self_type: TypeId,
    ) -> Result<(), &'static str> {
        self.path(reference.definition, None)?;
        let subject = match self
            .facts
            .associated
            .schema(reference.definition)
            .and_then(|schema| self.facts.types.kind(schema.self_type))
        {
            Some(Kind::Parameter(parameter)) => Some((parameter, self_type)),
            _ => return Err("type name trait has no Self parameter"),
        };
        self.declared(reference.definition, &reference.arguments, subject)
    }
    fn implementation_path(
        &mut self,
        owner: &Owner,
        self_type: TypeId,
        reference: Option<&TraitRef>,
    ) -> Result<(), &'static str> {
        let parent = self.implementation_parent(owner)?;
        let in_self = match self.characteristic(self_type)? {
            Some(declaration) => self.parent(declaration, self.definition(declaration)?)? == parent,
            None => false,
        };
        let in_trait = match reference {
            Some(reference) => {
                let declaration = self.definition(reference.definition)?;
                self.parent(reference.definition, declaration)? == parent
            }
            None => false,
        };
        if in_self || in_trait {
            if reference.is_none() && self.plain(self_type)? {
                return self.ty(self_type);
            }
            return self.qualified(self_type, reference);
        }
        match parent {
            Parent::Module(module) => self.module_path(module)?,
            Parent::Item(item) => self.path(item, None)?,
            Parent::Associated(_) => return Err("type name implementation is inside a member"),
        }
        self.push("::<impl ")?;
        if let Some(reference) = reference {
            self.trait_reference(reference, self_type)?;
            self.push(" for ")?;
        }
        self.ty(self_type)?;
        self.push(">")
    }
    /// The bound argument of a parameter of a printed template.
    fn substituted(&self, ty: TypeId) -> Result<Option<Kind>, &'static str> {
        let kind = self
            .facts
            .types
            .kind(ty)
            .ok_or("type name has an invalid type")?;
        let Kind::Parameter(parameter) = kind else {
            return Ok(Some(kind));
        };
        match self.bindings.iter().find(|(bound, _)| *bound == parameter) {
            Some((_, Binding::Argument(Argument::Type(ty)))) => Ok(self.facts.types.kind(*ty)),
            Some(_) => Err("type name implementation has an unprintable self type"),
            None => Ok(None),
        }
    }
    /// A self type printed without `<..>` in an impl's qualified form.
    fn plain(&self, ty: TypeId) -> Result<bool, &'static str> {
        Ok(matches!(
            self.substituted(ty)?,
            Some(Kind::Adt(..) | Kind::Foreign(_) | Kind::Primitive(_))
        ))
    }
    /// The declaration that locates an impl's self type, as rustc's
    /// `characteristic_def_id_of_type` finds it.
    fn characteristic(&self, ty: TypeId) -> Result<Option<DefId>, &'static str> {
        Ok(match self.substituted(ty)? {
            Some(Kind::Adt(item, _) | Kind::Foreign(item) | Kind::FunctionItem { item, .. }) => {
                Some(DefId(item.0))
            }
            Some(
                Kind::Array { element, .. }
                | Kind::ArrayTerm { element, .. }
                | Kind::Slice(element)
                | Kind::Pattern { base: element, .. }
                | Kind::Pointer {
                    pointee: element, ..
                }
                | Kind::Reference {
                    referent: element, ..
                },
            ) => self.characteristic(element)?,
            Some(Kind::Tuple(elements)) => {
                let elements = self
                    .facts
                    .types
                    .list(elements)
                    .ok_or("type name has an invalid type list")?;
                let mut found = None;
                for &element in elements {
                    found = self.characteristic(element)?;
                    if found.is_some() {
                        break;
                    }
                }
                found
            }
            None | Some(Kind::Primitive(_) | Kind::Never | Kind::Function { .. }) => None,
            Some(
                Kind::Parameter(_)
                | Kind::Projection(_)
                | Kind::Opaque(..)
                | Kind::Future { .. }
                | Kind::Dynamic { .. }
                | Kind::Closure { .. },
            ) => {
                return Err("type name of an implementation for this self type is not implemented");
            }
        })
    }
    /// The arguments shown after a nominal or trait path: all but the trailing
    /// ones that equal their declared defaults, whose `Self` is `subject`.
    fn declared(
        &mut self,
        owner: DefId,
        arguments: &[Argument],
        subject: Option<(ParameterId, TypeId)>,
    ) -> Result<(), &'static str> {
        let shown = self.shown(owner, arguments, subject)?;
        let shown = &arguments[..shown];
        if shown.is_empty() {
            return Ok(());
        }
        self.push("<")?;
        self.separated(shown.iter().copied())?;
        self.push(">")
    }
    fn shown(
        &mut self,
        owner: DefId,
        arguments: &[Argument],
        subject: Option<(ParameterId, TypeId)>,
    ) -> Result<usize, &'static str> {
        let facts = self.facts;
        let parameters = facts
            .generics
            .parameters
            .get(&owner)
            .map_or(&[][..], Vec::as_slice);
        if parameters
            .iter()
            .all(|parameter| parameter.default.is_none())
        {
            return Ok(arguments.len());
        }
        if parameters.len() != arguments.len() {
            return Err("type name arguments differ from their declaration's parameters");
        }
        let mut shown = arguments.len();
        while let Some(last) = shown.checked_sub(1) {
            let Some(default) = parameters[last].default else {
                break;
            };
            let mut bindings = Vec::with_capacity(shown);
            if let Some((parameter, ty)) = subject {
                let text = self.rendered(|printer| printer.ty(ty))?;
                bindings.push((parameter, Binding::Text(text.into())));
            }
            for (parameter, &argument) in parameters.iter().zip(arguments).take(last) {
                if let Some(id) = self.parameter_identity(parameter.argument)? {
                    let text = self.rendered(|printer| printer.argument(argument))?;
                    bindings.push((id, Binding::Text(text.into())));
                }
            }
            let actual = self.rendered(|printer| printer.argument(arguments[last]))?;
            let expected = self.rendered(|printer| {
                printer.with_bindings(bindings, |printer| printer.argument(default))
            })?;
            if actual != expected {
                break;
            }
            shown = last;
        }
        Ok(shown)
    }
    fn parameter_identity(&self, argument: Argument) -> Result<Option<ParameterId>, &'static str> {
        let types = &self.facts.types;
        match argument {
            Argument::Lifetime(_) => Ok(None),
            Argument::Type(ty) => match types.kind(ty) {
                Some(Kind::Parameter(parameter)) => Ok(Some(parameter)),
                _ => Err("type name declaration has an invalid type parameter"),
            },
            Argument::Const(id) => match types.const_kind(id) {
                Some(ConstKind::Parameter(parameter)) => Ok(Some(parameter)),
                _ => Err("type name declaration has an invalid const parameter"),
            },
        }
    }
}
