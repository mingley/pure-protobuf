//! Memory limits. Needs glibc, whose allocator the counter wraps.
#![cfg(all(target_os = "linux", target_env = "gnu"))]
#![allow(unused_imports, clippy::all)]

use v4_parity as protos;

#[path = "../../heap.rs"]
mod heap;
#[path = "../../memory.rs"]
mod memory;
#[path = "../../target.rs"]
mod target;
