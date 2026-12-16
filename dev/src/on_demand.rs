//! Optional storage for infrequently used compiler tables.
//!
//! Keep only a pointer in the owning structure until the first write.
//! Allocation is explicit. A present but empty table can signal that a
//! particular analysis is enabled, so reads must leave that state alone.

#[derive(Clone, Default)]
pub(crate) struct OnDemand<T>(Option<Box<T>>);

impl<T> OnDemand<T> {
    pub(crate) fn get(&self) -> Option<&T> {
        self.0.as_deref()
    }

    pub(crate) fn get_mut(&mut self) -> Option<&mut T> {
        self.0.as_deref_mut()
    }

    // A live index into this table can only be issued after allocation.
    // Unlike ensure(), never allocate during reads or while replaying an index.
    #[track_caller]
    pub(crate) fn indexed(&self) -> &T {
        let Some(table) = self.get() else {
            unreachable!("live index into unallocated {}", std::any::type_name::<T>());
        };
        table
    }

    #[track_caller]
    pub(crate) fn indexed_mut(&mut self) -> &mut T {
        let Some(table) = self.get_mut() else {
            unreachable!("live index into unallocated {}", std::any::type_name::<T>());
        };
        table
    }

    pub(crate) fn ensure(&mut self) -> &mut T
    where
        T: Default,
    {
        self.0.get_or_insert_with(Box::default)
    }

    // Passes that need exclusive access to the owner temporarily take the
    // table, then restore its allocation for reuse after draining it.
    pub(crate) fn take(&mut self) -> Option<Box<T>> {
        self.0.take()
    }

    pub(crate) fn restore(&mut self, table: Box<T>) {
        self.0 = Some(table);
    }
}

impl<T> OnDemand<Vec<T>> {
    pub(crate) fn as_slice(&self) -> &[T] {
        self.get().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn from_slice(items: &[T]) -> Self
    where
        T: Clone,
    {
        Self((!items.is_empty()).then(|| Box::new(items.to_vec())))
    }
}
