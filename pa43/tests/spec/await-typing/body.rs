#![feature(const_trait_impl)]
#![cfg_attr(not(rustc_oracle), feature(no_core, lang_items, rustc_attrs, auto_traits))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(internal_features, dead_code)]

mod fixture;

pub async fn observe(value: fixture::Start, before: u8) -> (u8, u16) {
    let saved = before;
    let ready = value.await;
    (saved, ready)
}

fn main() {}
