#![feature(error_generic_member_access)]
use core::error::Request;
pub fn probe(request: &mut Request<'_>) { request.provide_ref::<str>("x"); }
