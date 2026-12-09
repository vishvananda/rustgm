//! Every consuming root checks its actual scope/body/frame against one summary.
use super::{BinderIndex, HeaderIndex, Summary, Types, Work, g, s};
use crate::support::crates::owner_catalog::{BodyRef, DeclarationRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in super::super) struct Context {
    pub owner: DeclarationRef,
    pub frame: Option<g::BinderRef>,
    pub body: Option<BodyRef>,
}
impl Types {
    pub(in super::super) fn root(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        ty: g::TypeRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let summary = self.summary(ty, work)?;
        self.check_at(headers, context, ty.0 as usize, summary, work)
    }
    pub(in super::super) fn const_parameter_root(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        term: s::ConstRef,
        formal: g::TypeRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let (actual, parameter) = super::node_rows::const_argument_domain(
            headers,
            self.profile.declaration_policies(),
            term,
            work,
        )?;
        let types = &headers.rows().types;
        if s::const_formal_type(types, actual)? != s::const_formal_type(types, formal)? {
            return Err("source const argument changed its parameter type");
        }
        if let Some(slot) = parameter {
            Self::check(
                headers,
                context,
                Summary {
                    parameter: Some(slot),
                    ..Summary::default()
                },
                work,
            )
        } else {
            self.root(headers, context, actual, work)
        }
    }

    pub(in super::super) fn default_root(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        formal: s::SlotRef,
        value: g::TypeRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let summary = self.summary(value, work)?;
        if summary
            .parameter
            .is_some_and(|parameter| parameter.0 >= formal.0)
        {
            return Err("source type default uses its own or a later generic parameter");
        }
        self.check_at(headers, context, value.0 as usize, summary, work)
    }

    pub(in super::super) fn function_application(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        application: s::FunctionApplicationRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        work.charge(1)?;
        if application.0 as usize >= self.function_count {
            return Err("source function use crosses its typed application namespace");
        }
        let index = self.type_count + application.0 as usize;
        self.check_at(headers, context, index, self.summaries[index], work)
    }
    pub(in super::super) fn trait_application(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        application: s::TraitApplicationRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        work.charge(1)?;
        if application.0 as usize >= headers.rows().trait_applications.len() {
            return Err("source trait use crosses its typed application namespace");
        }
        let index = self.type_count + self.function_count + application.0 as usize;
        self.check_at(headers, context, index, self.summaries[index], work)
    }
    pub(in super::super) fn alias_root(
        &self,
        headers: &HeaderIndex<'_>,
        alias: s::TypeAliasHeader,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let summary = self.summary(alias.target, work)?;
        if summary.parameter.is_none() {
            return Err("source alias recipe does not use its declared type formal");
        }
        self.check_at(
            headers,
            Context {
                owner: alias.declaration,
                frame: None,
                body: None,
            },
            alias.target.0 as usize,
            summary,
            work,
        )
    }

    pub(in super::super) fn closed_root(
        &self,
        ty: g::TypeRef,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        Ok(closed(self.summary(ty, work)?))
    }
    pub(in super::super) fn has_function(
        &self,
        ty: g::TypeRef,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        Ok(self.summary(ty, work)?.has_function)
    }
    pub(in super::super) fn region_independent(
        &self,
        ty: g::TypeRef,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        let summary = self.summary(ty, work)?;
        Ok(summary.body.is_none() && summary.bound.is_none() && summary.nominal_depth.is_none())
    }
    pub(in super::super) fn closed_application(
        &self,
        application: s::FunctionApplicationRef,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        work.charge(1)?;
        if application.0 as usize >= self.function_count {
            return Err("source application classification crosses its typed namespace");
        }
        Ok(closed(
            self.summaries[self.type_count + application.0 as usize],
        ))
    }
    pub(in super::super) fn application_has_function(
        &self,
        application: s::FunctionApplicationRef,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        work.charge(1)?;
        if application.0 as usize >= self.function_count {
            return Err("source application classification crosses its typed namespace");
        }
        Ok(self.summaries[self.type_count + application.0 as usize].has_function)
    }

    pub(in super::super) fn region(
        &self,
        headers: &HeaderIndex<'_>,
        binders: &BinderIndex<'_>,
        context: Context,
        region: s::RegionRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let summary = super::node_rows::region_summary(
            headers,
            binders,
            region,
            self.profile.declaration_policies(),
            work,
        )?;
        Self::check(headers, context, summary, work)
    }

    fn check_at(
        &self,
        headers: &HeaderIndex<'_>,
        context: Context,
        index: usize,
        summary: Summary,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        Self::check(headers, context, summary, work)?;
        self.check_sizing(headers, context.owner, index, work)
    }
    fn check(
        headers: &HeaderIndex<'_>,
        context: Context,
        summary: Summary,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        work.charge(1)?;
        if let Some(slot) = summary.parameter
            && !headers.scopes().contains(context.owner, slot, work)?
        {
            return Err("source consuming type root captures another parameter owner");
        }
        if let Some(mut depth) = summary.nominal_depth {
            let mut frame = context
                .frame
                .ok_or("source nominal region root lost its enclosing binder")?;
            let binders = &headers.rows().binders;
            while depth > 0 {
                work.charge(1)?;
                frame = binders
                    .get(frame.0 as usize)
                    .and_then(|row| row.parent)
                    .ok_or("source nominal region escaped its enclosing binder")?;
                depth -= 1;
            }
            let row = binders
                .get(frame.0 as usize)
                .ok_or("source nominal region lost its declaration binder")?;
            if row.parent.is_some() || row.kind != s::BinderKind::DeclarationHeader {
                return Err("source nominal region did not resolve to its declaration header");
            }
        }
        if summary.body.is_some_and(|body| Some(body) != context.body) {
            return Err("source consuming type root captures another original allocation");
        }
        if summary
            .bound
            .is_some_and(|bound| Some(bound.frame) != context.frame)
        {
            return Err("source consuming type root belongs to another current binder frame");
        }
        Ok(())
    }
}

fn closed(summary: Summary) -> bool {
    summary.parameter.is_none()
        && summary.nominal_depth.is_none()
        && summary.body.is_none()
        && summary.bound.is_none()
}
