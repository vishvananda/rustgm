//! Retained recipes describe the selected sized storage, not permission to drop it.
use crate::{
    body::{
        drops::{self, glue},
        ir::Owner,
    },
    sema::{compiler_items::DropGlueSelection, model::Declarations},
    types::{Kind, instance::Instance},
};

pub(crate) struct Plan {
    pub(super) selected: DropGlueSelection,
    pub(super) recipes: glue::Recipes,
    pub(super) root: Option<glue::Id>,
    methods: Vec<Option<Instance>>,
}

impl Plan {
    pub(crate) fn check_code(
        &self,
        facts: &Declarations,
        code: &super::Code,
    ) -> Result<(), &'static str> {
        let Owner::Function {
            definition,
            signature,
            execution: Some(execution),
        } = code.owner
        else {
            return Err("explicit cleanup requires its complete materialized helper Code");
        };
        let selected = self.selected;
        if definition != selected.definition
            || signature != selected.signature
            || code.instance != Some(selected.instance)
            || code.source != selected.source
            || code.result != crate::types::TypeId::UNIT
            || !code.const_context
        {
            return Err("explicit cleanup Code changed its authored helper identity");
        }
        let Some(Kind::Function { bound_regions, .. }) = facts.types.kind(execution) else {
            return Err("explicit cleanup Code lost its execution signature");
        };
        if bound_regions > 1 {
            return Err("explicit cleanup Code has unexpected region binders");
        }
        let (receiver, _) = selected.const_input(&facts.types, execution, bound_regions)?;
        let mut parameters = code.locals.iter().filter_map(|local| match local.kind {
            crate::body::ir::LocalKind::Parameter(ordinal) => Some((ordinal, local.ty)),
            _ => None,
        });
        if parameters.next() != Some((0, receiver)) || parameters.next().is_some() {
            return Err("explicit cleanup Code changed its original receiver parameter");
        }
        Ok(())
    }

    pub(crate) fn prepare(
        facts: &mut Declarations,
        selected: DropGlueSelection,
        byte_limit: usize,
    ) -> Result<Self, &'static str> {
        selected.check_const_input(&facts.types)?;
        let mut methods = Vec::new();
        for implementation in facts.destructors.implementations() {
            facts.charge_caller_inputs(4, 0)?;
            methods.push(drops::method(facts, implementation)?);
        }
        let mut catalog =
            glue::Catalog::new(&facts.types, &facts.aggregates, &facts.members, &methods)?;
        let root = catalog.demand(selected.element)?;
        let work = catalog.steps();
        let recipes = catalog.into_recipes();
        facts.charge_caller_inputs(work, 0)?;
        let slots = recipes.recipes().len();
        let retained = size_of::<Self>()
            .saturating_add(recipes.allocation_bytes())
            .saturating_add(slots.saturating_mul(size_of::<Option<Instance>>()));
        if retained > byte_limit {
            return Err("explicit constant cleanup recipes exceed their retained byte limit");
        }
        let mut methods = Vec::new();
        methods
            .try_reserve_exact(slots)
            .map_err(|_| "explicit cleanup method allocation failed")?;
        for recipe in recipes.recipes() {
            facts.charge_caller_inputs(1, 0)?;
            if !matches!(
                recipe.kind,
                glue::Shape::Fields(_)
                    | glue::Shape::Variants(_)
                    | glue::Shape::Array { .. }
                    | glue::Shape::Slice { .. }
            ) {
                return Err(
                    "explicit constant cleanup requires a sized product, enum, array or slice recipe",
                );
            }
            methods.push(method(facts, *recipe)?);
        }
        Ok(Self {
            selected,
            recipes,
            root,
            methods,
        })
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.recipes.allocation_bytes())
            .saturating_add(crate::support::retained::vector(&self.methods))
    }

    pub(crate) fn methods(&self) -> impl Iterator<Item = Instance> + '_ {
        self.methods.iter().copied().flatten()
    }

    pub(super) fn method(&self, id: glue::Id) -> Result<Option<Instance>, &'static str> {
        self.methods
            .get(id.0 as usize)
            .copied()
            .ok_or("explicit cleanup lost its recipe method slot")
    }
}

fn method(
    facts: &mut Declarations,
    recipe: glue::Recipe,
) -> Result<Option<Instance>, &'static str> {
    if recipe.method.is_none() {
        return Ok(None);
    }
    let selected = crate::sema::destructors::select(facts, recipe.ty)?
        .ok_or("explicit cleanup lost its actual selected destructor")?;
    let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(selected.ty()) else {
        return Err("explicit cleanup lost its selected destructor owner");
    };
    match recipe.method {
        Some(glue::Method::Definition(definition) | glue::Method::Unresolved(definition))
            if definition.0 == item.0 => {}
        Some(glue::Method::Instance(actual)) if actual == selected => {}
        _ => return Err("explicit cleanup changed its selected destructor identity"),
    }
    let definition = crate::resolve::model::DefId(item.0);
    crate::types::destruction::validate_method(&mut facts.types, selected, item, recipe.ty)?;
    if !facts.is_const_function(definition)
        || facts.const_default_member(selected)?.is_some()
        || facts.recorded_caller_tracking(definition)?
    {
        return Err("explicit cleanup requires its actual written const destructor body");
    }
    facts.check_const_member_execution(definition)?;
    facts
        .source_bindings
        .as_deref()
        .ok_or("explicit cleanup lost its source catalog")?
        .check_const_call(definition)?;
    Ok(Some(selected))
}
