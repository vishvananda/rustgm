#![allow(internal_features,unused_features,dead_code,unused_macros,unused_attributes,unexpected_cfgs)]
#![feature(link_cfg)]
#[link(name="candidate",kind="static",modifiers="-bundle",cfg(target_feature="crt-static"))]
#[link(name="c",cfg(not(target_feature="crt-static")))]
unsafe extern "C"{}
