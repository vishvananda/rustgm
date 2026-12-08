#![feature(const_trait_impl)]
#![cfg_attr(not(rustc_oracle), feature(no_core, lang_items, rustc_attrs, auto_traits))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(internal_features, dead_code)]

mod fixture;

pub async fn observe(value: fixture::Start) -> bool {
    value.await
}

fn main() {}
