// A fresh single-threaded process owns this environment.
fn main() {
    let key = "RUSTGM_EDITION_FIXTURE";
    #[cfg(pointer)]
    {
        let remove: unsafe fn(&'static str) = std::env::remove_var::<&'static str>;
        remove(key);
    }
    #[cfg(explicit)]
    {
        // SAFETY: This program has one thread and no other environment users.
        unsafe {
            std::env::set_var(key, "42");
            std::env::remove_var(key);
        }
    }
    #[cfg(not(any(pointer, explicit)))]
    {
        use std::env::set_var as set;
        set(key, "42");
        assert_eq!(std::env::var(key).unwrap(), "42");
        std::env::remove_var(key);
    }
}
