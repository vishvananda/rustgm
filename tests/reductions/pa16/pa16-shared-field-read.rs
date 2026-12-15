pub struct State<'a> {
    value: &'a u8,
    count: u8,
}

impl State<'_> {
    fn count(&mut self) -> &mut u8 {
        &mut self.count
    }

    pub fn equal(&mut self) -> bool {
        #[cfg(late)]
        let count = self.count();
        #[cfg(not(slot))]
        let item = &*self.value;
        #[cfg(slot)]
        let item = &self.value;
        #[cfg(not(late))]
        let count = self.count();
        #[cfg(slot)]
        let item = *item;
        *item == *count
    }
}
