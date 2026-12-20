//! Trait work budgets.
//!
//! A budget guards against a runaway search, so it bounds the trait work of
//! one item, as rustc bounds each query, rather than the size of the crate.
//! A pass over items gives each item its own budget. Results that an earlier
//! item cached cost a later item nothing, and work outside any item stays
//! charged to the crate.

use super::{Checker, Result, Site};

// The trait work one item, or the crate between items, may spend.
const LIMIT: usize = 1_000_000;

/// The crate's trait work, set aside while a pass budgets its items.
///
/// A pass that an open item demands shares that item's budget instead, so a
/// cycle of demands cannot restart it.
#[derive(Clone, Copy)]
#[must_use]
pub(in crate::names::types) struct ItemTraitBudgets(Option<usize>);

impl super::TraitTable {
    // Distinct source bodies increase the work needed to discover their
    // dispatch targets. Refund only work already spent between selections.
    // Even a large new allowance cannot let one proof exceed LIMIT.
    pub(in crate::names::types) fn credit_instance_work(&mut self, links: usize) {
        self.work = self.work.saturating_sub(links);
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn spend_trait_work(&mut self, source: Site) -> Result<()> {
        self.charge_trait_work(source, 1)
    }

    pub(in crate::names::types) fn with_instance_trait_budget<T>(
        &mut self,
        select: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        // Source proof and executable discovery are separate whole-crate
        // passes. Give discovery one budget, shared by all its instances.
        let budgets = self.start_item_trait_budgets();
        let result = select(self);
        self.finish_item_trait_budgets(budgets);
        result
    }

    /// Start a pass that gives each item its own trait work budget.
    pub(in crate::names::types) fn start_item_trait_budgets(&mut self) -> ItemTraitBudgets {
        let traits = &mut self.typed.traits;
        if traits.item_work {
            return ItemTraitBudgets(None);
        }
        traits.item_work = true;
        ItemTraitBudgets(Some(std::mem::take(&mut traits.work)))
    }

    /// Give the pass's next item a fresh budget.
    pub(in crate::names::types) fn next_item_trait_budget(&mut self, budgets: ItemTraitBudgets) {
        if budgets.0.is_some() {
            self.typed.traits.work = 0;
        }
    }

    /// Return to the crate's budget after the pass's last item.
    pub(in crate::names::types) fn finish_item_trait_budgets(&mut self, budgets: ItemTraitBudgets) {
        if let ItemTraitBudgets(Some(work)) = budgets {
            self.typed.traits.item_work = false;
            self.typed.traits.work = work;
        }
    }

    pub(super) fn charge_trait_work(&mut self, source: Site, count: usize) -> Result<()> {
        self.typed.traits.work += count;
        if self.typed.traits.work > LIMIT {
            return Err(self.error(
                source,
                "trait implementation candidate work budget exhausted",
            ));
        }
        Ok(())
    }
}
