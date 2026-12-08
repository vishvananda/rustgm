//! A source request or a real defining macro may admit the keyword.
use super::{Checker, Error, NodeId};
use crate::{resolve::bindings::FeatureName, syntax::token_tree::Span};

impl Checker<'_> {
    pub(super) fn require_super_let(&self, node: NodeId) -> Result<(), Error> {
        let key = self.key(node);
        if self.report.package.requested_super_let(key.file)? {
            return Ok(());
        }
        let start = self
            .report
            .package
            .unit(key.file)
            .configured
            .ast
            .node(node)
            .span
            .start;
        let keyword = Span {
            start,
            end: start + 5,
        };
        let feature = FeatureName::new("super_let").map_err(|message| self.error(node, message))?;
        if self
            .report
            .macro_allowances()
            .allows_at(key.file, keyword, &feature)?
        {
            Ok(())
        } else {
            Err(self.error(node, "super let requires super_let"))
        }
    }
}
