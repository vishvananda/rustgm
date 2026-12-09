//! Read the checked provider without letting the interpreter consult source text.
use super::{Evaluator, Failure};
use crate::{
    resolve::{body_origin::BodyOrigin, model::DefId},
    sema::compiler_items::ieee_extrema::{self, Operation},
    types::instance::Instance,
};

impl Evaluator<'_> {
    pub(crate) fn checked_float_extremum(
        &self,
        instance: Instance,
        source: BodyOrigin,
    ) -> Result<Option<(DefId, Operation)>, Failure> {
        Ok(ieee_extrema::select(
            self.facts(),
            self.queries.report,
            instance,
            source,
        )?)
    }
}
