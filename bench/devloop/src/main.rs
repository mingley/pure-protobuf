//! Dev-loop measurement harness (SB-03): deterministic,
//! iteration-friendly metrics for codec operations and loopback RPC
//! shapes.
//!
//! Each cell runs in a child process (`devloop run-cell <id>`), which
//! reports exact heap allocations/bytes (counting `GlobalAlloc`) and
//! wall time as JSON. The parent optionally wraps the child in
//! `perf stat` (instructions, syscalls), `strace -c` (syscalls), or
//! valgrind/callgrind (instructions), and aggregates repeats into
//! versioned JSON. Instruction counts are differential: the parent runs
//! the same child at N and 2N measured-loop iterations with identical
//! preparation and reports `(count_2n - count_n) / N`, removing process
//! startup and setup from the per-op value. Missing tools yield
//! `not_run` for that metric, never a pass. `--baseline` compares two
//! reports with the win-rule thresholds from the scoreboard.
#![allow(
    clippy::disallowed_methods,
    reason = "devloop is a synchronous CLI harness, not async runtime code"
)]

use serde::{Deserialize, Serialize};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::RefCell;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod adoption_rpc;
mod blob;
mod counters;
#[path = "../cells/map.rs"]
mod map_cells;
mod scheduler_rpc;
mod tat_preflight;
#[path = "../cells/text.rs"]
mod text_cells;
mod tonic_transport_rpc;
use counters::{parse_callgrind_instructions, parse_perf_instructions, parse_strace_summary};

/// Report schema version. Bump on any breaking JSON change.
const SCHEMA: &str = "devloop/1";

/// Counting allocator: exact per-run heap allocations and bytes.
/// Only the timed phase counts (see [`AllocGuard`]); setup, teardown
/// and JSON printing happen outside the window.
struct CountingAlloc;

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static ALLOC_ARMED: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && ALLOC_ARMED.load(Ordering::Relaxed) == 1 {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let out = unsafe { System.realloc(ptr, layout, new_size) };
        if !out.is_null() && ALLOC_ARMED.load(Ordering::Relaxed) == 1 {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        }
        out
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Arms the counting window; disarms on drop and reports totals.
struct AllocGuard;

impl AllocGuard {
    fn arm() -> Self {
        ALLOC_COUNT.store(0, Ordering::Relaxed);
        ALLOC_BYTES.store(0, Ordering::Relaxed);
        ALLOC_ARMED.store(1, Ordering::Relaxed);
        // The copy window matches the alloc window exactly: warmup runs
        // before arming on every cell.
        pbrs::copy_counts::reset_copy_counts();
        pbrs_grpc::reset_copy_counts();
        AllocGuard
    }

    fn totals(&self) -> (u64, u64) {
        (
            ALLOC_COUNT.load(Ordering::Relaxed),
            ALLOC_BYTES.load(Ordering::Relaxed),
        )
    }
}

impl Drop for AllocGuard {
    fn drop(&mut self) {
        ALLOC_ARMED.store(0, Ordering::Relaxed);
    }
}

/// One metric value: measured, or explicitly not run with a reason.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", content = "data", rename_all = "snake_case")]
enum Metric {
    Measured { value: f64, unit: String },
    NotRun { reason: String },
}

impl<'de> Deserialize<'de> for Metric {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawMetric {
            status: String,
            data: Box<serde_json::value::RawValue>,
        }

        #[derive(Deserialize)]
        struct Measured {
            value: f64,
            unit: String,
        }

        #[derive(Deserialize)]
        struct NotRun {
            reason: String,
        }

        // With serde_json's arbitrary_precision feature, buffering a
        // data-before-status enum as generic Serde content represents JSON
        // numbers as maps. Defer just the payload and parse it with the
        // selected typed variant, preserving duplicate-field validation.
        let raw = RawMetric::deserialize(deserializer)?;
        match raw.status.as_str() {
            "measured" => {
                let data: Measured =
                    serde_json::from_str(raw.data.get()).map_err(serde::de::Error::custom)?;
                Ok(Self::Measured {
                    value: data.value,
                    unit: data.unit,
                })
            }
            "not_run" => {
                let data: NotRun =
                    serde_json::from_str(raw.data.get()).map_err(serde::de::Error::custom)?;
                Ok(Self::NotRun {
                    reason: data.reason,
                })
            }
            _ => Err(serde::de::Error::unknown_variant(
                &raw.status,
                &["measured", "not_run"],
            )),
        }
    }
}

impl Metric {
    fn measured(value: f64, unit: &str) -> Self {
        Metric::Measured {
            value,
            unit: unit.to_owned(),
        }
    }

    fn not_run(reason: impl Into<String>) -> Self {
        Metric::NotRun {
            reason: reason.into(),
        }
    }
}

/// Aggregate of one cell over its repeats.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CellResult {
    id: String,
    kind: String,
    codec: String,
    iters: u64,
    repeats: u32,
    /// Per-operation medians across repeats.
    instructions: Metric,
    /// How the instruction metric was collected. Added without changing
    /// the schema version so older devloop/1 readers can ignore it.
    #[serde(default = "default_instruction_method")]
    instruction_method: String,
    /// Common adoption input identifier, checked across differential children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_wire_fingerprint: Option<String>,
    /// Prepared RPC input length; absent in historical reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_wire_bytes: Option<u64>,
    /// Fresh encoding uses separate objects for warmup and measurement.
    /// Absent in historical reports, whose caches could be warmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_encode_profile: Option<String>,
    allocs: Metric,
    alloc_bytes: Metric,
    syscalls: Metric,
    /// Futex-family syscalls per op, counted for the whole child process.
    /// Includes wakes, unsuccessful waits, and setup/teardown overhead;
    /// it does not isolate blocking waits or lock acquisitions.
    #[serde(default = "metric_predates_locks")]
    locks: Metric,
    wall_ns: Metric,
    /// Relative stddev of wall time across repeats (0..1), when known.
    wall_cv: Option<f64>,
    /// Per-op medians of the SB-13 copy counters across repeats.
    /// Missing on reports predating the metric.
    #[serde(default)]
    copy_counts: Option<CopyCountsMed>,
}

/// Per-op medians of one cell's copy counters.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CopyCountsMed {
    wire_calls: f64,
    wire_bytes: f64,
    #[serde(default)]
    emit_calls: f64,
    #[serde(default)]
    emit_bytes: f64,
    carry_calls: f64,
    carry_bytes: f64,
    chunk_slices: f64,
    chunk_slice_bytes: f64,
    encode_calls: f64,
    encode_bytes: f64,
    serialize_calls: f64,
    serialize_bytes: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_segments: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_bytes: Option<f64>,
}

fn copy_medians(counts: &[CopyCountsJson], iters: u64, repeats: usize) -> CopyCountsMed {
    macro_rules! med {
        ($field:ident) => {
            median(
                counts
                    .iter()
                    .map(|c| c.$field as f64 / iters as f64)
                    .collect(),
            )
        };
    }
    let optional_median = |read: fn(&CopyCountsJson) -> Option<u64>| {
        if counts.len() != repeats {
            return None;
        }
        let values = counts
            .iter()
            .map(|count| read(count).map(|value| value as f64 / iters as f64))
            .collect::<Option<Vec<_>>>()?;
        Some(median(values))
    };
    CopyCountsMed {
        wire_calls: med!(wire_calls),
        wire_bytes: med!(wire_bytes),
        emit_calls: med!(emit_calls),
        emit_bytes: med!(emit_bytes),
        carry_calls: med!(carry_calls),
        carry_bytes: med!(carry_bytes),
        chunk_slices: med!(chunk_slices),
        chunk_slice_bytes: med!(chunk_slice_bytes),
        encode_calls: med!(encode_calls),
        encode_bytes: med!(encode_bytes),
        serialize_calls: med!(serialize_calls),
        serialize_bytes: med!(serialize_bytes),
        shared_segments: optional_median(|count| count.shared_segments),
        shared_bytes: optional_median(|count| count.shared_bytes),
    }
}

fn metric_predates_locks() -> Metric {
    Metric::not_run("report predates the locks metric")
}

fn default_instruction_method() -> String {
    "whole_process_legacy".to_owned()
}

/// Whole-run report.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Report {
    schema: String,
    host: HostInfo,
    devloop_commit: String,
    cells: Vec<CellResult>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HostInfo {
    os: String,
    arch: String,
    cpu: String,
    rustc: String,
    perf: bool,
    strace: bool,
    valgrind: bool,
}

/// Child output: one JSON line on stdout.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChildOutput {
    cell: String,
    iters: u64,
    allocs: u64,
    alloc_bytes: u64,
    wall_ns: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_wire_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_wire_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_encode_profile: Option<String>,
    /// Per-site user-space copy counts over the timed window (SB-13).
    /// Missing on outputs predating the metric; all zeros when the
    /// `copy-counts` features are off.
    #[serde(default)]
    copy_counts: Option<CopyCountsJson>,
}

/// Serializable union of the pbrs and pbrs-grpc copy counters.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CopyCountsJson {
    wire_calls: u64,
    wire_bytes: u64,
    #[serde(default)]
    emit_calls: u64,
    #[serde(default)]
    emit_bytes: u64,
    carry_calls: u64,
    carry_bytes: u64,
    chunk_slices: u64,
    chunk_slice_bytes: u64,
    encode_calls: u64,
    encode_bytes: u64,
    serialize_calls: u64,
    serialize_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_segments: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_bytes: Option<u64>,
}

fn read_copy_counts() -> CopyCountsJson {
    let rt = pbrs::copy_counts::copy_counts();
    let grpc = pbrs_grpc::copy_counts();
    CopyCountsJson {
        wire_calls: rt.wire_calls,
        wire_bytes: rt.wire_bytes,
        emit_calls: rt.emit_calls,
        emit_bytes: rt.emit_bytes,
        carry_calls: grpc.carry_calls,
        carry_bytes: grpc.carry_bytes,
        chunk_slices: grpc.chunk_slices,
        chunk_slice_bytes: grpc.chunk_slice_bytes,
        encode_calls: grpc.encode_calls,
        encode_bytes: grpc.encode_bytes,
        serialize_calls: grpc.serialize_calls,
        serialize_bytes: grpc.serialize_bytes,
        shared_segments: Some(grpc.shared_segments),
        shared_bytes: Some(grpc.shared_bytes),
    }
}

fn host_info() -> HostInfo {
    HostInfo {
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        cpu: cpu_name(),
        rustc: rustc_version(),
        perf: tool_exists("perf"),
        strace: tool_exists("strace"),
        valgrind: tool_exists("valgrind"),
    }
}

fn tool_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

fn cpu_name() -> String {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|info| {
                info.lines().find_map(|line| {
                    line.strip_prefix("model name")
                        .and_then(|rest| rest.strip_prefix("\t: "))
                        .map(str::to_owned)
                })
            })
            .unwrap_or_else(|| "unknown".to_owned())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("sysctl")
            .arg("-n")
            .arg("machdep.cpu.brand_string")
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        "unknown".to_owned()
    }
}

fn rustc_version() -> String {
    std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn git_commit() -> String {
    if let Ok(commit) = std::env::var("PBRS_DEVLOOP_COMMIT")
        && !commit.trim().is_empty()
    {
        return commit;
    }
    std::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

fn wall_cv(samples: &[f64]) -> Option<f64> {
    if samples.len() < 2 {
        return None;
    }
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    if mean <= 0.0 {
        return None;
    }
    let var = samples.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / samples.len() as f64;
    Some(var.sqrt() / mean)
}

fn usage() -> String {
    "usage:\n\
     \x20 devloop list\n\
     \x20 devloop run-cell <id> --iters N [--warmup N] [--prepare-iters N]\n\
     \x20 devloop run [--cells a,b] [--iters N] [--repeats N] [--out FILE]\n\
     \x20 devloop compare --baseline FILE [--current FILE] [--rpc] [--budget FILE]\n\
     \x20 devloop sizes\n\
     \x20 devloop scheduler-check\n\
     \x20 devloop map-transports [--iters N]\n"
        .to_owned()
}

// ---------------------------------------------------------------------------
// Codec cells: one populated TestAllTypesProto3 specimen per codec.
// The pbrs specimen is built by hand (mirroring bench's tat_populated);
// prost and v4 specimens parse the same wire bytes, which also proves
// wire compatibility. Touch walks a fixed representative field set.

use pbrs::gencode::{NestedMessage, TestAllTypesProto3 as PbrsTat};
use pbrs::prelude::*;
use prost013::Message as _;
use protobuf::Parse as _;

mod pbrs_cases {
    #![allow(dead_code, unused, non_snake_case, clippy::all)]
    include!(concat!(env!("OUT_DIR"), "/pbrs_cases/codec_cases.rs"));
}

mod otlp {
    #![allow(dead_code, unused, non_snake_case, clippy::all)]
    include!(concat!(env!("OUT_DIR"), "/pbrs_otlp/trace.rs"));
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProstEmpty {}

#[derive(Clone, PartialEq, prost::Message)]
struct ProstId {
    #[prost(int64, tag = "1")]
    id: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProstName {
    #[prost(string, tag = "1")]
    name: String,
}

fn pbrs_specimen() -> PbrsTat {
    let mut nested = NestedMessage::new();
    nested.set_a(9);
    let mut m = PbrsTat::new();
    m.set_optional_int32(7);
    m.set_optional_int64(1 << 40);
    m.set_optional_uint32(99);
    m.set_optional_string("ada lovelace");
    m.set_optional_bytes(&b"notes"[..]);
    m.set_optional_nested_message(nested);
    for i in 0..8 {
        m.repeated_int32_mut().push(i);
        m.packed_int32_mut().push(i * 3);
    }
    for i in 0..4 {
        m.map_int32_int32_mut().insert(i, i * i);
    }
    m
}

fn pbrs_packed_256() -> PbrsTat {
    let mut m = PbrsTat::new();
    for i in 0..256 {
        m.packed_int32_mut().push(i);
    }
    m
}

fn pbrs_unpacked_256() -> PbrsTat {
    let mut m = PbrsTat::new();
    for i in 0..256 {
        m.repeated_int32_mut().push(i);
    }
    m
}

fn pbrs_tags_32() -> PbrsTat {
    let mut m = PbrsTat::new();
    for i in 0..32 {
        m.repeated_string_mut().push(format!("t{i:02}"));
    }
    m
}

fn pbrs_specimen_for_cell(cell: &str) -> PbrsTat {
    if let Some(size) = map_cells::size_for_cell(cell) {
        return map_cells::specimen(size);
    }
    match cell {
        "codec.pbrs.packed_256_owned_decode" | "codec.pbrs.packed_256_parse_touch" => {
            pbrs_packed_256()
        }
        "codec.pbrs.unpacked_256_owned_decode" | "codec.pbrs.unpacked_256_parse_touch" => {
            pbrs_unpacked_256()
        }
        "codec.pbrs.tags_32_owned_decode" | "codec.pbrs.tags_32_parse_touch" => pbrs_tags_32(),
        _ => pbrs_specimen(),
    }
}

fn touch_pbrs(m: &PbrsTat) -> u64 {
    let mut acc = m.optional_int32() as u64;
    acc = acc.wrapping_add(m.optional_int64() as u64);
    acc = acc.wrapping_add(m.optional_uint32() as u64);
    acc = acc.wrapping_add(m.optional_string().as_bytes().len() as u64);
    acc = acc.wrapping_add(m.optional_bytes().len() as u64);
    if let Some(n) = m.optional_nested_message_opt() {
        acc = acc.wrapping_add(n.a() as u64);
    }
    for i in m.repeated_int32().iter() {
        acc = acc.wrapping_add(i as u64);
    }
    for (k, v) in m.map_int32_int32().iter() {
        acc = acc.wrapping_add(k as u64).wrapping_add(v as u64);
    }
    for i in m.packed_int32().iter() {
        acc = acc.wrapping_add(i as u64);
    }
    for s in m.repeated_string().iter() {
        acc = acc.wrapping_add(s.as_view().as_bytes().len() as u64);
    }
    acc
}

fn touch_prost(m: &prost_tat::TestAllTypesProto3) -> u64 {
    let mut acc = m.optional_int32 as u64;
    acc = acc.wrapping_add(m.optional_int64 as u64);
    acc = acc.wrapping_add(m.optional_uint32 as u64);
    acc = acc.wrapping_add(m.optional_string.len() as u64);
    acc = acc.wrapping_add(m.optional_bytes.len() as u64);
    if let Some(n) = &m.optional_nested_message {
        acc = acc.wrapping_add(n.a as u64);
    }
    for i in m.repeated_int32.iter() {
        acc = acc.wrapping_add(*i as u64);
    }
    for (k, v) in m.map_int32_int32.iter() {
        acc = acc.wrapping_add(*k as u64).wrapping_add(*v as u64);
    }
    for i in m.packed_int32.iter() {
        acc = acc.wrapping_add(*i as u64);
    }
    for s in m.repeated_string.iter() {
        acc = acc.wrapping_add(s.len() as u64);
    }
    acc
}

fn touch_v4(m: &v4_tat::TestAllTypesProto3) -> u64 {
    touch_v4_view(m.as_view())
}

fn touch_v4_view(m: v4_tat::TestAllTypesProto3View<'_>) -> u64 {
    let mut acc = m.optional_int32() as u64;
    acc = acc.wrapping_add(m.optional_int64() as u64);
    acc = acc.wrapping_add(m.optional_uint32() as u64);
    acc = acc.wrapping_add(m.optional_string().len() as u64);
    acc = acc.wrapping_add(m.optional_bytes().len() as u64);
    if m.has_optional_nested_message() {
        acc = acc.wrapping_add(m.optional_nested_message().a() as u64);
    }
    for i in m.repeated_int32().iter() {
        acc = acc.wrapping_add(i as u64);
    }
    for (k, v) in m.map_int32_int32().iter() {
        acc = acc.wrapping_add(k as u64).wrapping_add(v as u64);
    }
    for i in m.packed_int32().iter() {
        acc = acc.wrapping_add(i as u64);
    }
    for s in m.repeated_string().iter() {
        acc = acc.wrapping_add(s.len() as u64);
    }
    acc
}

struct CodecCase {
    wire: Vec<u8>,
    pbrs_msg: PbrsTat,
    prost_msg: prost_tat::TestAllTypesProto3,
    v4_msg: v4_tat::TestAllTypesProto3,
    pbrs_empty: pbrs_cases::Empty,
    pbrs_id: pbrs_cases::Id,
    pbrs_name80: pbrs_cases::Name,
    prost_empty: ProstEmpty,
    prost_id: ProstId,
    prost_name80: ProstName,
    small_empty_wire: Vec<u8>,
    small_id_wire: Vec<u8>,
    small_name80_wire: Vec<u8>,
    small_scratch: RefCell<Vec<u8>>,
    /// Separately parsed messages for fresh-encode (parsed outside the
    /// timer, each encoded exactly once).
    pbrs_fresh: Vec<PbrsTat>,
    prost_fresh: Vec<prost_tat::TestAllTypesProto3>,
    v4_fresh: Vec<v4_tat::TestAllTypesProto3>,
    text: Option<text_cells::TextCase>,
}

impl CodecCase {
    fn prepare(cell: &str, iters: u64) -> Self {
        let pbrs_msg = pbrs_specimen_for_cell(cell);
        let text = cell
            .starts_with("codec.pbrs.text.")
            .then(|| text_cells::TextCase::prepare(&pbrs_msg));
        let wire = pbrs::Serialize::serialize(&pbrs_msg).expect("pbrs wire");
        let prost_msg =
            prost_tat::TestAllTypesProto3::decode(wire.as_slice()).expect("prost cross-parse");
        let v4_msg = v4_tat::TestAllTypesProto3::parse(&wire).expect("v4 cross-parse");
        let pbrs_empty = pbrs_cases::Empty::new();
        let prost_empty = ProstEmpty::default();
        let mut pbrs_id = pbrs_cases::Id::new();
        pbrs_id.set_id(7);
        let prost_id = ProstId { id: 7 };
        let mut pbrs_name80 = pbrs_cases::Name::new();
        let name80 = "x".repeat(80);
        pbrs_name80.set_name(name80.as_str());
        let prost_name80 = ProstName { name: name80 };
        let small_empty_wire = pbrs_empty.serialize().expect("empty wire");
        let small_id_wire = pbrs_id.serialize().expect("id wire");
        let small_name80_wire = pbrs_name80.serialize().expect("name80 wire");
        assert_eq!(
            prost::Message::encode_to_vec(&prost_empty),
            small_empty_wire
        );
        assert_eq!(prost::Message::encode_to_vec(&prost_id), small_id_wire);
        assert_eq!(
            prost::Message::encode_to_vec(&prost_name80),
            small_name80_wire
        );
        // Checksums must agree: same observable content on all three.
        let (a, b, c) = (
            touch_pbrs(&PbrsTat::parse(&wire).expect("pbrs cross-parse")),
            touch_prost(&prost_msg),
            touch_v4(&v4_msg),
        );
        assert_eq!((a, b, c), (a, a, a), "touch checksums must agree");
        // Validate complete fixture values with preparation-only copies. No
        // getter touches a measured message or its fresh-encode pool here.
        tat_preflight::check_wire(cell, &wire);
        // Only fresh encoding consumes pre-parsed messages. The unused
        // parse/drop work can swamp a small whole-process instruction delta.
        let (pbrs_fresh, prost_fresh, v4_fresh) = match cell {
            "codec.pbrs.fresh_encode" => (
                (0..iters)
                    .map(|_| PbrsTat::parse(&wire).expect("fresh pbrs"))
                    .collect(),
                Vec::new(),
                Vec::new(),
            ),
            "codec.prost.fresh_encode" => (
                Vec::new(),
                (0..iters)
                    .map(|_| {
                        prost_tat::TestAllTypesProto3::decode(wire.as_slice()).expect("fresh prost")
                    })
                    .collect(),
                Vec::new(),
            ),
            "codec.v4.fresh_encode" => (
                Vec::new(),
                Vec::new(),
                (0..iters)
                    .map(|_| v4_tat::TestAllTypesProto3::parse(&wire).expect("fresh v4"))
                    .collect(),
            ),
            _ => (Vec::new(), Vec::new(), Vec::new()),
        };
        CodecCase {
            wire,
            pbrs_msg,
            prost_msg,
            v4_msg,
            pbrs_empty,
            pbrs_id,
            pbrs_name80,
            prost_empty,
            prost_id,
            prost_name80,
            small_empty_wire,
            small_id_wire,
            small_name80_wire,
            small_scratch: RefCell::new(Vec::new()),
            pbrs_fresh,
            prost_fresh,
            v4_fresh,
            text,
        }
    }
}

/// Run one codec work unit; returns a sink to defeat DCE.
fn codec_work(cell: &str, case: &CodecCase, i: usize) -> u64 {
    if let Some(value) = map_cells::work(cell, &case.wire, &case.pbrs_msg) {
        return black_box(value);
    }
    if let Some(text) = &case.text
        && let Some(value) = text_cells::work(cell, text)
    {
        return black_box(value);
    }
    match cell {
        "codec.pbrs.fresh_encode" => black_box(
            pbrs::Serialize::serialize(&case.pbrs_fresh[i])
                .expect("enc")
                .len() as u64,
        ),
        "codec.pbrs.cached_encode" => black_box(
            pbrs::Serialize::serialize(&case.pbrs_msg)
                .expect("enc")
                .len() as u64,
        ),
        "codec.pbrs.owned_decode" => {
            black_box(PbrsTat::parse(&case.wire).expect("dec").optional_int32() as u64)
        }
        "codec.pbrs.parse_touch" => {
            black_box(touch_pbrs(&PbrsTat::parse(&case.wire).expect("dec")))
        }
        "codec.pbrs.packed_256_owned_decode"
        | "codec.pbrs.unpacked_256_owned_decode"
        | "codec.pbrs.tags_32_owned_decode" => {
            black_box(PbrsTat::parse(&case.wire).expect("dec").optional_int32() as u64)
        }
        "codec.pbrs.packed_256_parse_touch"
        | "codec.pbrs.unpacked_256_parse_touch"
        | "codec.pbrs.tags_32_parse_touch" => {
            black_box(touch_pbrs(&PbrsTat::parse(&case.wire).expect("dec")))
        }
        "codec.pbrs.small_empty_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            pbrs::Serialize::encode(&case.pbrs_empty, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.pbrs.small_id_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            pbrs::Serialize::encode(&case.pbrs_id, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.pbrs.small_name80_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            pbrs::Serialize::encode(&case.pbrs_name80, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.pbrs.small_empty_decode" => black_box(
            pbrs_cases::Empty::parse(&case.small_empty_wire)
                .expect("dec")
                .compute_size(),
        ),
        "codec.pbrs.small_id_decode" => black_box(
            pbrs_cases::Id::parse(&case.small_id_wire)
                .expect("dec")
                .id() as u64,
        ),
        "codec.pbrs.small_name80_decode" => black_box(
            pbrs_cases::Name::parse(&case.small_name80_wire)
                .expect("dec")
                .name()
                .as_bytes()
                .len() as u64,
        ),
        "codec.prost.small_empty_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            prost::Message::encode(&case.prost_empty, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.prost.small_id_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            prost::Message::encode(&case.prost_id, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.prost.small_name80_encode" => {
            let mut out = case.small_scratch.borrow_mut();
            out.clear();
            prost::Message::encode(&case.prost_name80, &mut *out).expect("enc");
            black_box(out.len() as u64)
        }
        "codec.prost.small_empty_decode" => black_box(
            <ProstEmpty as prost::Message>::decode(case.small_empty_wire.as_slice())
                .expect("dec")
                .eq(&case.prost_empty) as u64,
        ),
        "codec.prost.small_id_decode" => black_box(
            <ProstId as prost::Message>::decode(case.small_id_wire.as_slice())
                .expect("dec")
                .id as u64,
        ),
        "codec.prost.small_name80_decode" => black_box(
            <ProstName as prost::Message>::decode(case.small_name80_wire.as_slice())
                .expect("dec")
                .name
                .len() as u64,
        ),
        "codec.prost.fresh_encode" => {
            let mut buf = Vec::new();
            prost013::Message::encode(&case.prost_fresh[i], &mut buf).expect("enc");
            black_box(buf.len() as u64)
        }
        "codec.prost.cached_encode" => {
            let mut buf = Vec::new();
            prost013::Message::encode(&case.prost_msg, &mut buf).expect("enc");
            black_box(buf.len() as u64)
        }
        "codec.prost.owned_decode" => black_box(
            prost_tat::TestAllTypesProto3::decode(case.wire.as_slice())
                .expect("dec")
                .optional_int32 as u64,
        ),
        "codec.prost.parse_touch" => black_box(touch_prost(
            &prost_tat::TestAllTypesProto3::decode(case.wire.as_slice()).expect("dec"),
        )),
        "codec.v4.fresh_encode" => black_box(
            protobuf::Serialize::serialize(&case.v4_fresh[i])
                .expect("enc")
                .len() as u64,
        ),
        "codec.v4.cached_encode" => black_box(
            protobuf::Serialize::serialize(&case.v4_msg)
                .expect("enc")
                .len() as u64,
        ),
        "codec.v4.owned_decode" => black_box(
            v4_tat::TestAllTypesProto3::parse(&case.wire)
                .expect("dec")
                .optional_int32() as u64,
        ),
        "codec.v4.parse_touch" => black_box(touch_v4(
            &v4_tat::TestAllTypesProto3::parse(&case.wire).expect("dec"),
        )),
        _ => panic!("unknown codec cell {cell}"),
    }
}

fn codec_cells() -> Vec<(&'static str, &'static str)> {
    let mut out = vec![
        ("codec.pbrs.fresh_encode", "pbrs"),
        ("codec.pbrs.cached_encode", "pbrs"),
        ("codec.pbrs.owned_decode", "pbrs"),
        ("codec.pbrs.parse_touch", "pbrs"),
        ("codec.pbrs.packed_256_owned_decode", "pbrs"),
        ("codec.pbrs.packed_256_parse_touch", "pbrs"),
        ("codec.pbrs.unpacked_256_owned_decode", "pbrs"),
        ("codec.pbrs.unpacked_256_parse_touch", "pbrs"),
        ("codec.pbrs.tags_32_owned_decode", "pbrs"),
        ("codec.pbrs.tags_32_parse_touch", "pbrs"),
        ("codec.pbrs.small_empty_encode", "pbrs"),
        ("codec.pbrs.small_empty_decode", "pbrs"),
        ("codec.pbrs.small_id_encode", "pbrs"),
        ("codec.pbrs.small_id_decode", "pbrs"),
        ("codec.pbrs.small_name80_encode", "pbrs"),
        ("codec.pbrs.small_name80_decode", "pbrs"),
        ("codec.prost.fresh_encode", "prost"),
        ("codec.prost.cached_encode", "prost"),
        ("codec.prost.owned_decode", "prost"),
        ("codec.prost.parse_touch", "prost"),
        ("codec.prost.small_empty_encode", "prost"),
        ("codec.prost.small_empty_decode", "prost"),
        ("codec.prost.small_id_encode", "prost"),
        ("codec.prost.small_id_decode", "prost"),
        ("codec.prost.small_name80_encode", "prost"),
        ("codec.prost.small_name80_decode", "prost"),
        ("codec.v4.fresh_encode", "v4-upb"),
        ("codec.v4.cached_encode", "v4-upb"),
        ("codec.v4.owned_decode", "v4-upb"),
        ("codec.v4.parse_touch", "v4-upb"),
    ];
    out.extend_from_slice(map_cells::CELLS);
    out.extend_from_slice(text_cells::CELLS);
    out.extend(blob::blob_cells());
    out
}

// ---------------------------------------------------------------------------
// RPC cells: closed-loop loopback (concurrency 1) over 127.0.0.1.
// pbrs-grpc serves the in-tree helloworld Greeter; tonic serves the
// echo.proto service. Codecs differ per stack by construction, so
// cross-stack deltas are NOT fair transport comparisons until SB-01
// qualifies the tonic setup; within-stack repeats are exact.

use pbrs_grpc::codec::prost::Message as ProstGrpcMessage;
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, ChannelConfig, Request, Router, Rpc, Service, Streaming};

struct Echod;

fn hello_req(payload: &[u8]) -> HelloRequest {
    let mut r = HelloRequest::new();
    r.set_name(String::from_utf8_lossy(payload));
    r
}

fn hello_reply(payload: &[u8]) -> HelloReply {
    let mut r = HelloReply::new();
    r.set_message(String::from_utf8_lossy(payload));
    r
}

impl Greeter for Echod {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<pbrs_grpc::Response<HelloReply>, pbrs_grpc::Status> {
        let name = request.get_ref().name().to_str().unwrap_or("").to_owned();
        Ok(pbrs_grpc::Response::new(hello_reply(name.as_bytes())))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<pbrs_grpc::Response<HelloReply>, pbrs_grpc::Status> {
        let mut inbound = request.into_inner();
        let mut last = String::new();
        while let Some(msg) = inbound.message().await? {
            last = msg.name().to_str().unwrap_or("").to_owned();
        }
        Ok(pbrs_grpc::Response::new(hello_reply(last.as_bytes())))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<pbrs_grpc::Response<Streaming<HelloReply>>, pbrs_grpc::Status> {
        let name = request.get_ref().name().to_str().unwrap_or("").to_owned();
        let (tx, stream) = Streaming::channel(8);
        drop(tokio::spawn(async move {
            for part in name.split(',') {
                if tx.send(hello_reply(part.as_bytes())).await.is_err() {
                    break;
                }
            }
        }));
        Ok(pbrs_grpc::Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<pbrs_grpc::Response<Streaming<HelloReply>>, pbrs_grpc::Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        drop(tokio::spawn(async move {
            while let Ok(Some(msg)) = inbound.message().await {
                let name = msg.name().to_str().unwrap_or("").to_owned();
                if tx.send(hello_reply(name.as_bytes())).await.is_err() {
                    break;
                }
            }
        }));
        Ok(pbrs_grpc::Response::new(stream))
    }
}

pub mod echo {
    tonic::include_proto!("devloop");
}

use echo::echo_server::{Echo as TonicEcho, EchoServer};
use echo::{EchoReply as TonicReply, EchoRequest as TonicRequest};

struct TonicEchod;

#[tonic::async_trait]
impl TonicEcho for TonicEchod {
    async fn unary(
        &self,
        request: tonic::Request<TonicRequest>,
    ) -> Result<tonic::Response<TonicReply>, tonic::Status> {
        let payload = request.into_inner().payload;
        Ok(tonic::Response::new(TonicReply { payload }))
    }

    type ServerStreamStream =
        tokio_stream::wrappers::ReceiverStream<Result<TonicReply, tonic::Status>>;

    async fn server_stream(
        &self,
        request: tonic::Request<TonicRequest>,
    ) -> Result<tonic::Response<Self::ServerStreamStream>, tonic::Status> {
        let req = request.into_inner();
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        drop(tokio::spawn(async move {
            for _ in 0..req.replies.max(1) {
                if tx
                    .send(Ok(TonicReply {
                        payload: req.payload.clone(),
                    }))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }));
        Ok(tonic::Response::new(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
    }
}

struct ProstNativeEchod;

impl Service for ProstNativeEchod {
    const NAME: &'static str = "devloop.Echo";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Unary" => {
                rpc.unary(
                    |request: Request<ProstGrpcMessage<TonicRequest>>| async move {
                        let request = request.into_inner().0;
                        Ok::<_, pbrs_grpc::Status>(pbrs_grpc::Response::new(ProstGrpcMessage(
                            TonicReply {
                                payload: request.payload,
                            },
                        )))
                    },
                )
                .await;
            }
            "ServerStream" => {
                rpc.server_streaming(
                    |request: Request<ProstGrpcMessage<TonicRequest>>| async move {
                        let request = request.into_inner().0;
                        let (tx, stream) = Streaming::channel(8);
                        drop(tokio::spawn(async move {
                            for _ in 0..request.replies.max(1) {
                                if tx
                                    .send(ProstGrpcMessage(TonicReply {
                                        payload: request.payload.clone(),
                                    }))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }));
                        Ok::<_, pbrs_grpc::Status>(pbrs_grpc::Response::new(stream))
                    },
                )
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

fn rpc_cells() -> Vec<(&'static str, &'static str)> {
    vec![
        ("rpc.pbrs.unary", "pbrs-grpc"),
        ("rpc.pbrs.server_stream", "pbrs-grpc"),
        ("rpc.pbrs.unary_compressed", "pbrs-grpc"),
        ("rpc.pbrs.server_stream_compressed", "pbrs-grpc"),
        ("rpc.prost.unary", "pbrs-grpc-prost"),
        ("rpc.prost.server_stream", "pbrs-grpc-prost"),
        ("rpc.tonic_prost.unary", "tonic-prost"),
        ("rpc.tonic_prost.server_stream", "tonic-prost"),
        // Legacy names for the same Tonic + Prost workload.
        ("rpc.tonic.unary", "tonic"),
        ("rpc.tonic.server_stream", "tonic"),
    ]
}

/// 1 KiB ASCII payload; valid UTF-8 so both codecs carry it as a string.
fn rpc_payload() -> Vec<u8> {
    vec![b'x'; 1024]
}

async fn rpc_pbrs_unary(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        GreeterServer::new(Echod)
            .serve_listener(listener)
            .await
            .ok();
    }));
    let client = GreeterClient::connect(addr).await.expect("connect");
    // Warmup outside the window: one call to settle the connection.
    client
        .say_hello(Request::new(hello_req(payload)))
        .await
        .expect("warmup");
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .say_hello(Request::new(hello_req(payload)))
            .await
            .expect("unary");
        sink = sink.wrapping_add(resp.into_inner().message().to_str().unwrap_or("").len() as u64);
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.pbrs.unary", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

async fn rpc_pbrs_server_stream(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        GreeterServer::new(Echod)
            .serve_listener(listener)
            .await
            .ok();
    }));
    let client = GreeterClient::connect(addr).await.expect("connect");
    // Four comma-separated chunks -> four replies per RPC.
    let chunk = String::from_utf8_lossy(&payload[..256]).into_owned();
    let name = format!("{chunk},{chunk},{chunk},{chunk}");
    let resp = client
        .server_hello(Request::new(hello_req(name.as_bytes())))
        .await
        .expect("warmup headers");
    let mut inbound = resp.into_inner();
    while inbound.message().await.expect("warmup msg").is_some() {}
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .server_hello(Request::new(hello_req(name.as_bytes())))
            .await
            .expect("headers");
        let mut inbound = resp.into_inner();
        while let Some(msg) = inbound.message().await.expect("msg") {
            sink = sink.wrapping_add(msg.message().to_str().unwrap_or("").len() as u64);
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.pbrs.server_stream", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

/// 32 KiB mixed payload: compressible text plus deterministic
/// incompressible bytes, so the compressed cells exercise the codec at a
/// realistic ratio instead of memcpy-of-zeros or pure entropy.
fn rpc_compressed_payload() -> Vec<u8> {
    let mut out = Vec::with_capacity(32 * 1024);
    let mut x: u64 = 0x243f_6a88_85a3_08d3;
    while out.len() < 32 * 1024 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if out.len() % 64 < 32 {
            out.extend_from_slice(b"the quick brown fox jumps over ");
        } else {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    out.truncate(32 * 1024);
    out
}

async fn rpc_pbrs_unary_compressed(iters: u64) -> u64 {
    let payload = rpc_compressed_payload();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        GreeterServer::new(Echod)
            .send_compressed()
            .serve_listener(listener)
            .await
            .ok();
    }));
    let channel = Channel::connect_with(addr, ChannelConfig::new().send_compressed(true))
        .await
        .expect("connect");
    let client = GreeterClient::new(channel);
    client
        .say_hello(Request::new(hello_req(&payload)))
        .await
        .expect("warmup");
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .say_hello(Request::new(hello_req(&payload)))
            .await
            .expect("unary");
        sink = sink.wrapping_add(resp.into_inner().message().to_str().unwrap_or("").len() as u64);
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.pbrs.unary_compressed", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

async fn rpc_pbrs_server_stream_compressed(iters: u64) -> u64 {
    let payload = rpc_compressed_payload();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        GreeterServer::new(Echod)
            .send_compressed()
            .serve_listener(listener)
            .await
            .ok();
    }));
    let channel = Channel::connect_with(addr, ChannelConfig::new().send_compressed(true))
        .await
        .expect("connect");
    let client = GreeterClient::new(channel);
    // Four comma-separated chunks -> four replies per RPC.
    let chunk = String::from_utf8_lossy(&payload[..8192]).into_owned();
    let name = format!("{chunk},{chunk},{chunk},{chunk}");
    let resp = client
        .server_hello(Request::new(hello_req(name.as_bytes())))
        .await
        .expect("warmup headers");
    let mut inbound = resp.into_inner();
    while inbound.message().await.expect("warmup msg").is_some() {}
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .server_hello(Request::new(hello_req(name.as_bytes())))
            .await
            .expect("headers");
        let mut inbound = resp.into_inner();
        while let Some(msg) = inbound.message().await.expect("msg") {
            sink = sink.wrapping_add(msg.message().to_str().unwrap_or("").len() as u64);
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json(
            "rpc.pbrs.server_stream_compressed",
            iters,
            allocs,
            bytes,
            wall
        )
    );
    black_box(sink)
}

fn lb_cells() -> Vec<(&'static str, &'static str)> {
    // The steady pick cells use one ready address for pick_first and
    // three for each other policy. The ORCA cell also changes a report.
    vec![
        ("lb.pick_first.pick", "pbrs-grpc"),
        ("lb.round_robin.pick", "pbrs-grpc"),
        ("lb.weighted_round_robin.pick", "pbrs-grpc"),
        ("lb.ring_hash.pick", "pbrs-grpc"),
        ("lb.least_request.pick", "pbrs-grpc"),
        ("lb.priority.pick", "pbrs-grpc"),
        ("lb.outlier_detection.pick", "pbrs-grpc"),
        ("lb.random_subsetting_experimental.pick", "pbrs-grpc"),
        ("lb.weighted_round_robin.report_and_pick", "pbrs-grpc"),
    ]
}

/// Shared three-address ready steady state for the multi-endpoint
/// picker cells.
fn lb_ready_addrs() -> Vec<pbrs_grpc::resolver::ResolvedAddress> {
    use pbrs_grpc::resolver::ResolvedAddress;
    (0..3)
        .map(|i| ResolvedAddress::Tcp(format!("127.0.0.1:{}", 50_051 + i).parse().expect("addr")))
        .collect()
}

/// Steady-state pick cost for one policy (CH-10 harness).
///
/// The policy is preloaded to its ready steady state outside the guard;
/// the loop measures one `pick()` per op: allocations (must be zero)
/// and instructions. The separately collected futex metric covers the
/// whole child process; a current-thread runtime reduces worker parking
/// but does not remove process setup and teardown from that count.
async fn lb_pick_first_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::{Pick, PickFirst};
    use pbrs_grpc::resolver::ResolvedAddress;

    let policy = PickFirst::from_config(None);
    policy
        .update(vec![ResolvedAddress::Tcp(
            "127.0.0.1:50051".parse().expect("addr"),
        )])
        .await;
    for _ in 0..2000 {
        assert!(
            matches!(policy.pick().await, Pick::Use(_)),
            "steady pick must stay Use"
        );
    }
    // Warmup absorbs tokio's lazy runtime growth (the semaphore defer
    // queue reaches steady capacity), so the guarded loop measures the
    // pick alone: it must allocate nothing.
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        match policy.pick().await {
            Pick::Use(_) => sink = sink.wrapping_add(1),
            _ => panic!("steady pick must stay Use"),
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("lb.pick_first.pick", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

/// Guarded steady-state pick loop shared by the multi-endpoint
/// cells: `pick` runs once per op and must return `Pick::Use`
/// without allocating. The hash lane feeds ring hashing a varying
/// request hash (the wrapping op counter) so the loop cannot
/// over-fit one ring position.
macro_rules! lb_guarded_loop {
    ($cell:literal, $iters:expr, $pick:expr) => {{
        let iters: u64 = $iters;
        for _ in 0..2000 {
            assert!(
                matches!($pick, pbrs_grpc::lb::Pick::Use(_)),
                "steady pick must stay Use"
            );
        }
        // Warmup absorbs lazy growth (runtime, scheduler builds,
        // child creation) so the guarded loop measures the pick
        // alone: it must allocate nothing.
        let guard = AllocGuard::arm();
        let start = Instant::now();
        let mut sink = 0u64;
        for _ in 0..iters {
            match $pick {
                pbrs_grpc::lb::Pick::Use(_) => sink = sink.wrapping_add(1),
                _ => panic!("steady pick must stay Use"),
            }
        }
        let wall = start.elapsed();
        let (allocs, bytes) = guard.totals();
        drop(guard);
        eprintln!(
            "__CHILD__ {}",
            child_json($cell, iters, allocs, bytes, wall)
        );
        black_box(sink)
    }};
}

async fn lb_round_robin_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::RoundRobin;
    let policy = RoundRobin::new();
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!("lb.round_robin.pick", iters, policy.pick().await)
}

async fn lb_weighted_round_robin_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::WeightedRoundRobin;
    use pbrs_grpc::service_config::WeightedRoundRobinConfig;
    // With no reports, all three peers receive equal shares.
    let policy = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        weight_update_period: Duration::from_secs(3600),
        ..Default::default()
    });
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!("lb.weighted_round_robin.pick", iters, policy.pick().await)
}

/// Measure one changed ORCA report and one pick before the next refresh.
/// Keep one unhealthy peer in the table to exercise cached eligibility.
async fn lb_report_and_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::{HealthSignal, WeightedRoundRobin};
    use pbrs_grpc::orca::OrcaLoadReport;
    use pbrs_grpc::resolver::ResolvedAddress;
    use pbrs_grpc::service_config::WeightedRoundRobinConfig;

    let policy = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        blackout_period: Duration::ZERO,
        weight_update_period: Duration::from_secs(3600),
        ..Default::default()
    });
    let addresses: Vec<_> = (0..1024)
        .map(|i| ResolvedAddress::Tcp(([127, 0, 0, 1], 5000 + i).into()))
        .collect();
    policy.update(addresses.clone()).await;
    let reports = [0.25, 0.75].map(|utilization| {
        let mut report = OrcaLoadReport::new();
        report.set_application_utilization(utilization);
        report.set_rps_fractional(100.0);
        report
    });
    for (i, addr) in addresses.iter().enumerate() {
        policy.note_orca_report(addr, &reports[i % 2], false).await;
    }
    policy
        .note_health(&addresses[0], HealthSignal::Unhealthy)
        .await;
    let mut phase = 1;
    let picks = lb_guarded_loop!("lb.weighted_round_robin.report_and_pick", iters, {
        phase ^= 1;
        policy
            .note_orca_report(&addresses[1], &reports[phase], false)
            .await;
        policy.pick().await
    });
    let stats = policy.stats().await;
    assert_eq!(stats.reports_ignored, 0);
    assert!(stats.reports_accepted >= iters);
    picks
}

async fn lb_ring_hash_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::RingHash;
    let policy = RingHash::from_config(None);
    policy.update(lb_ready_addrs()).await;
    let cell = "lb.ring_hash.pick";
    for _ in 0..2000 {
        assert!(
            matches!(
                policy.pick_hash(Some(0x9E37_79B9)).await,
                pbrs_grpc::lb::Pick::Use(_)
            ),
            "steady pick must stay Use"
        );
    }
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        // Varying request hash, as real RPCs hash distinct metadata.
        match policy
            .pick_hash(Some(sink.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
            .await
        {
            pbrs_grpc::lb::Pick::Use(_) => sink = sink.wrapping_add(1),
            _ => panic!("steady pick must stay Use"),
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!("__CHILD__ {}", child_json(cell, iters, allocs, bytes, wall));
    black_box(sink)
}

async fn lb_least_request_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::LeastRequest;
    let policy = LeastRequest::from_config(None);
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!("lb.least_request.pick", iters, policy.pick().await)
}

async fn lb_priority_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::{Priority, ensure_default_policies_registered};
    use pbrs_grpc::service_config::{LbPolicyConfig, PriorityChildConfig, PriorityConfig};
    ensure_default_policies_registered();
    let policy = Priority::with_config(&PriorityConfig {
        children: [(
            "p0".to_owned(),
            PriorityChildConfig {
                config: vec![LbPolicyConfig::RoundRobin],
                ignore_reresolution_requests: false,
            },
        )]
        .into_iter()
        .collect(),
        priorities: vec!["p0".to_owned()],
    })
    .expect("priority config");
    // Flat update: all addresses feed the single priority.
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!("lb.priority.pick", iters, policy.pick().await)
}

async fn lb_outlier_detection_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::{OutlierDetection, ensure_default_policies_registered};
    use pbrs_grpc::service_config::{LbPolicyConfig, OutlierDetectionConfig};
    ensure_default_policies_registered();
    let policy = OutlierDetection::with_config(&OutlierDetectionConfig {
        interval: Duration::from_secs(3600),
        child_policy: vec![LbPolicyConfig::RoundRobin],
        ..Default::default()
    })
    .expect("outlier config");
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!("lb.outlier_detection.pick", iters, policy.pick().await)
}

async fn lb_random_subsetting_pick(iters: u64) -> u64 {
    use pbrs_grpc::lb::{RandomSubsetting, ensure_default_policies_registered};
    use pbrs_grpc::service_config::{LbPolicyConfig, RandomSubsettingConfig};
    ensure_default_policies_registered();
    let policy = RandomSubsetting::with_config(&RandomSubsettingConfig {
        subset_size: 2,
        child_policy: vec![LbPolicyConfig::RoundRobin],
    })
    .expect("subset config");
    policy.update(lb_ready_addrs()).await;
    lb_guarded_loop!(
        "lb.random_subsetting_experimental.pick",
        iters,
        policy.pick().await
    )
}

async fn rpc_prost_unary(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        Router::new()
            .add_service(ProstNativeEchod)
            .serve_listener(listener)
            .await
            .ok();
    }));
    let client = Channel::connect(addr).await.expect("connect");
    client
        .unary::<ProstGrpcMessage<TonicRequest>, ProstGrpcMessage<TonicReply>>(
            "/devloop.Echo/Unary",
            Request::new(ProstGrpcMessage(TonicRequest {
                payload: payload.to_vec(),
                replies: 0,
            })),
        )
        .await
        .expect("warmup");
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .unary::<ProstGrpcMessage<TonicRequest>, ProstGrpcMessage<TonicReply>>(
                "/devloop.Echo/Unary",
                Request::new(ProstGrpcMessage(TonicRequest {
                    payload: payload.to_vec(),
                    replies: 0,
                })),
            )
            .await
            .expect("unary");
        sink = sink.wrapping_add(resp.into_inner().0.payload.len() as u64);
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.prost.unary", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

async fn rpc_prost_server_stream(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        Router::new()
            .add_service(ProstNativeEchod)
            .serve_listener(listener)
            .await
            .ok();
    }));
    let client = Channel::connect(addr).await.expect("connect");
    let mut warmup = client
        .server_streaming::<ProstGrpcMessage<TonicRequest>, ProstGrpcMessage<TonicReply>>(
            "/devloop.Echo/ServerStream",
            Request::new(ProstGrpcMessage(TonicRequest {
                payload: payload.to_vec(),
                replies: 4,
            })),
        )
        .await
        .expect("warmup headers")
        .into_inner();
    while warmup.message().await.expect("warmup msg").is_some() {}
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let mut stream = client
            .server_streaming::<ProstGrpcMessage<TonicRequest>, ProstGrpcMessage<TonicReply>>(
                "/devloop.Echo/ServerStream",
                Request::new(ProstGrpcMessage(TonicRequest {
                    payload: payload.to_vec(),
                    replies: 4,
                })),
            )
            .await
            .expect("headers")
            .into_inner();
        while let Some(msg) = stream.message().await.expect("msg") {
            sink = sink.wrapping_add(msg.0.payload.len() as u64);
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.prost.server_stream", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

fn tonic_incoming(listener: tokio::net::TcpListener) -> tonic::transport::server::TcpIncoming {
    // serve_with_incoming ignores Server::tcp_nodelay. Reproduce tonic's
    // built-in listener default for our pre-bound ephemeral listener.
    tonic::transport::server::TcpIncoming::from(listener).with_nodelay(Some(true))
}

async fn rpc_tonic_unary(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(EchoServer::new(TonicEchod))
            .serve_with_incoming(tonic_incoming(listener))
            .await
            .ok();
    }));
    let mut client = echo::echo_client::EchoClient::connect(format!("http://{addr}"))
        .await
        .expect("connect");
    client
        .unary(TonicRequest {
            payload: payload.to_vec(),
            replies: 0,
        })
        .await
        .expect("warmup");
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let resp = client
            .unary(TonicRequest {
                payload: payload.to_vec(),
                replies: 0,
            })
            .await
            .expect("unary");
        sink = sink.wrapping_add(resp.into_inner().payload.len() as u64);
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.tonic.unary", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

async fn rpc_tonic_server_stream(iters: u64, payload: &[u8]) -> u64 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(EchoServer::new(TonicEchod))
            .serve_with_incoming(tonic_incoming(listener))
            .await
            .ok();
    }));
    let mut client = echo::echo_client::EchoClient::connect(format!("http://{addr}"))
        .await
        .expect("connect");
    let mut warmup = client
        .server_stream(TonicRequest {
            payload: payload.to_vec(),
            replies: 4,
        })
        .await
        .expect("warmup headers")
        .into_inner();
    while warmup.message().await.expect("warmup msg").is_some() {}
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        let mut stream = client
            .server_stream(TonicRequest {
                payload: payload.to_vec(),
                replies: 4,
            })
            .await
            .expect("headers")
            .into_inner();
        while let Some(msg) = stream.message().await.expect("msg") {
            sink = sink.wrapping_add(msg.payload.len() as u64);
        }
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!(
        "__CHILD__ {}",
        child_json("rpc.tonic.server_stream", iters, allocs, bytes, wall)
    );
    black_box(sink)
}

// ---------------------------------------------------------------------------
// Child protocol: `run-cell` prints exactly one `__CHILD__ <json>` line
// on stderr (stdout stays clean for tool wrappers that merge streams).

const FRESH_ENCODE_PROFILE: &str = "independent-warmup-v1";

fn is_fresh_encode_cell(cell: &str) -> bool {
    matches!(
        cell,
        "codec.pbrs.fresh_encode" | "codec.prost.fresh_encode" | "codec.v4.fresh_encode"
    )
}

fn require_fresh_encode_profile(cell: &str, profile: Option<&str>) {
    if is_fresh_encode_cell(cell) {
        assert_eq!(
            profile,
            Some(FRESH_ENCODE_PROFILE),
            "fresh encode measurement profile missing or incompatible for {cell}"
        );
    }
}

fn child_json(cell: &str, iters: u64, allocs: u64, bytes: u64, wall: Duration) -> String {
    child_json_with_input(cell, iters, allocs, bytes, wall, None)
}

fn child_json_with_input(
    cell: &str,
    iters: u64,
    allocs: u64,
    bytes: u64,
    wall: Duration,
    input_wire_fingerprint: Option<String>,
) -> String {
    child_json_with_input_bytes(
        cell,
        iters,
        allocs,
        bytes,
        wall,
        input_wire_fingerprint,
        None,
    )
}

fn child_json_with_input_bytes(
    cell: &str,
    iters: u64,
    allocs: u64,
    bytes: u64,
    wall: Duration,
    input_wire_fingerprint: Option<String>,
    input_wire_bytes: Option<u64>,
) -> String {
    serde_json::to_string(&ChildOutput {
        cell: cell.to_owned(),
        iters,
        allocs,
        alloc_bytes: bytes,
        wall_ns: wall.as_nanos() as u64,
        input_wire_fingerprint,
        input_wire_bytes,
        fresh_encode_profile: is_fresh_encode_cell(cell).then(|| FRESH_ENCODE_PROFILE.to_owned()),
        copy_counts: Some(read_copy_counts()),
    })
    .expect("child json")
}

fn run_codec_cell(cell: &str, iters: u64, warmup: u64, prepare_iters: u64) {
    let case = CodecCase::prepare(cell, prepare_iters.max(iters));
    let n = iters as usize;
    if is_fresh_encode_cell(cell) {
        if warmup != 0 {
            // Each warmup and measured object must be encoded only once.
            // Reusing measured objects here populated pbrs' packed caches.
            let warmup_case = CodecCase::prepare(cell, warmup);
            for i in 0..warmup as usize {
                black_box(codec_work(cell, &warmup_case, i));
            }
        }
    } else {
        for i in 0..warmup as usize {
            black_box(codec_work(cell, &case, i % n.max(1)));
        }
    }
    // Fresh-encode cells consume one message per iter; decode cells reuse
    // the wire bytes. All allocation happens inside the window.
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for i in 0..n {
        sink = sink.wrapping_add(codec_work(cell, &case, i));
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!("__CHILD__ {}", child_json(cell, iters, allocs, bytes, wall));
    black_box(sink);
}

fn run_blob_cell(cell: &str, iters: u64, warmup: u64) {
    let size = blob::blob_size_of(cell).expect("blob size");
    let case = blob::BlobCase::prepare(size);
    let n = iters as usize;
    for i in 0..warmup.min(iters) as usize {
        black_box(blob::blob_work(cell, &case, i % n.max(1)));
    }
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for i in 0..n {
        sink = sink.wrapping_add(blob::blob_work(cell, &case, i));
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    eprintln!("__CHILD__ {}", child_json(cell, iters, allocs, bytes, wall));
    black_box(sink);
}

fn run_adoption_codec_cell(cell: &str, iters: u64, warmup: u64) {
    // Preparation is independent of N: full equivalence/read/clone validation
    // and the same owned inputs precede both differential collector runs.
    let case = pbrs_adoption_corpus::workloads::CodecCase::prepare(cell);
    for _ in 0..warmup {
        black_box(case.work());
    }
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        sink = sink.wrapping_add(case.work());
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    let fingerprint = case.qualification()["wire_fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    eprintln!(
        "__CHILD__ {}",
        child_json_with_input(cell, iters, allocs, bytes, wall, Some(fingerprint))
    );
    black_box(sink);
}

#[cfg(feature = "bridge")]
fn run_adoption_bridge_cell(cell: &str, iters: u64, warmup: u64) {
    // Identical, fully read owned sources and actual API qualification precede
    // N and 2N. Target ownership/drop remain inside BridgeCase::work and thus
    // inside this existing allocator window. No codec-cost subtraction occurs.
    let case = pbrs_adoption_corpus::bridge::BridgeCase::prepare(cell);
    let qualification = case.qualification();
    case.require_timing_qualification();
    let fingerprint = qualification["wire_fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    pbrs_adoption_corpus::bridge::require_matching_input(Some(&fingerprint), Some(&fingerprint));
    let expected = if qualification["mode"] == "read_all" {
        qualification["read_checksum"].as_u64().unwrap()
    } else {
        1
    };
    for _ in 0..warmup {
        assert_eq!(black_box(case.work()), expected);
    }
    let guard = AllocGuard::arm();
    let start = Instant::now();
    let mut sink = 0u64;
    for _ in 0..iters {
        sink = sink.wrapping_add(case.work());
    }
    let wall = start.elapsed();
    let (allocs, bytes) = guard.totals();
    drop(guard);
    assert_eq!(
        sink,
        expected.wrapping_mul(iters),
        "bridge complete-work result changed"
    );
    eprintln!("__QUALIFICATION__ {}", qualification);
    eprintln!(
        "__CHILD__ {}",
        child_json_with_input(cell, iters, allocs, bytes, wall, Some(fingerprint))
    );
    black_box(sink);
}

fn all_cells() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut out = Vec::new();
    for (id, codec) in codec_cells() {
        out.push((id, "codec", codec));
    }
    for cell in pbrs_adoption_corpus::workloads::CELLS {
        out.push((cell.id, "codec", cell.codec.name()));
    }
    out.extend(adoption_rpc::cells());
    out.extend(tonic_transport_rpc::cells());
    for (id, codec) in rpc_cells() {
        out.push((id, "rpc", codec));
    }
    for (id, codec) in lb_cells() {
        out.push((id, "lb", codec));
    }
    // Append opt-in cells so every existing registry row retains its order.
    #[cfg(feature = "bridge")]
    for cell in pbrs_adoption_corpus::bridge::CELLS {
        out.push((cell.id, "codec", cell.direction.name()));
    }
    out
}

// ---------------------------------------------------------------------------
// Tool probes. Each returns a prefix argv to wrap the child, or None.
// Instructions: perf first, valgrind/callgrind second, else not_run.
// Syscalls: strace -c on Linux, else not_run.

struct Tools {
    perf: bool,
    strace: bool,
    valgrind: bool,
}

struct InstructionTool {
    wrapper: Vec<String>,
    method: &'static str,
}

struct InstructionTotal {
    total: f64,
    method: &'static str,
}

fn probe_tools() -> Tools {
    Tools {
        perf: tool_exists("perf"),
        strace: tool_exists("strace"),
        valgrind: tool_exists("valgrind"),
    }
}

fn instruction_tool(tools: &Tools) -> Option<InstructionTool> {
    if tools.perf {
        Some(InstructionTool {
            wrapper: vec![
                "perf".to_owned(),
                "stat".to_owned(),
                "-x,".to_owned(),
                "-e".to_owned(),
                "instructions".to_owned(),
                "--".to_owned(),
            ],
            method: "differential_perf_2n_minus_n",
        })
    } else if tools.valgrind {
        Some(InstructionTool {
            wrapper: vec![
                "valgrind".to_owned(),
                "--tool=callgrind".to_owned(),
                "--cache-sim=no".to_owned(),
                "--callgrind-out-file=/tmp/devloop-callgrind.%p".to_owned(),
            ],
            method: "differential_callgrind_2n_minus_n",
        })
    } else {
        None
    }
}

fn run_cell_process(
    exe: &std::path::Path,
    cell: &str,
    iters: u64,
    prepare_iters: u64,
    wrapper: &[String],
) -> (ChildOutput, String) {
    let mut cmd = std::process::Command::new(if wrapper.is_empty() {
        exe.as_os_str().to_owned()
    } else {
        wrapper[0].clone().into()
    });
    if !wrapper.is_empty() {
        cmd.args(&wrapper[1..]);
        cmd.arg(exe);
    }
    cmd.arg("run-cell")
        .arg(cell)
        .arg("--iters")
        .arg(iters.to_string())
        .arg("--prepare-iters")
        .arg(prepare_iters.to_string());
    let out = cmd.env("LC_ALL", "C").output().expect("spawn child");
    assert!(
        out.status.success(),
        "cell {cell} child failed: {}",
        String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(500)
            .collect::<String>()
    );
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let child_line = stderr
        .lines()
        .find_map(|line| line.strip_prefix("__CHILD__ "))
        .unwrap_or_else(|| panic!("cell {cell} printed no __CHILD__ line"));
    let child: ChildOutput = serde_json::from_str(child_line).expect("child json parses");
    (child, stderr)
}

/// Reject differential measurements prepared from different adoption inputs.
fn assert_adoption_input(cell: &str, first: Option<&str>, second: Option<&str>) {
    #[cfg(feature = "bridge")]
    if cell.starts_with("codec.adoption.bridge.") {
        pbrs_adoption_corpus::bridge::require_matching_input(first, second);
        return;
    }
    if cell.starts_with("codec.adoption.")
        || cell.starts_with("rpc.adoption.")
        || cell.starts_with("rpc.tonic_transport.")
    {
        assert!(
            first.is_some() && second.is_some(),
            "adoption input fingerprint missing"
        );
        assert_eq!(
            first, second,
            "adoption input fingerprint differs for {cell}"
        );
    }
}

/// Newly captured RPC rows also require the prepared input's length.
fn assert_rpc_input_bytes(cell: &str, first: Option<u64>, second: Option<u64>) {
    if cell.starts_with("rpc.adoption.") || cell.starts_with("rpc.tonic_transport.") {
        assert!(
            first.is_some() && second.is_some(),
            "RPC input length missing"
        );
        assert_eq!(first, second, "RPC input length differs for {cell}");
    }
}

fn run_child(
    exe: &std::path::Path,
    cell: &str,
    iters: u64,
    tools: &Tools,
) -> (
    ChildOutput,
    Option<InstructionTotal>,
    Option<f64>,
    Option<f64>,
) {
    let tool = instruction_tool(tools);
    let prepare_iters = if tool.is_some() {
        iters.checked_mul(2).expect("differential iters overflow")
    } else {
        iters
    };
    let wrapper: &[String] = tool.as_ref().map_or(&[], |t| t.wrapper.as_slice());
    let (child, stderr) = run_cell_process(exe, cell, iters, prepare_iters, wrapper);
    require_fresh_encode_profile(cell, child.fresh_encode_profile.as_deref());
    let first = parse_perf_instructions(&stderr).or_else(|| parse_callgrind_instructions(&stderr));
    let instructions = if let (Some(tool), Some(first)) = (tool.as_ref(), first) {
        let double_iters = iters.checked_mul(2).expect("differential iters overflow");
        let (double_child, double_stderr) =
            run_cell_process(exe, cell, double_iters, prepare_iters, &tool.wrapper);
        assert_eq!(double_child.iters, double_iters);
        require_fresh_encode_profile(cell, double_child.fresh_encode_profile.as_deref());
        assert_adoption_input(
            cell,
            child.input_wire_fingerprint.as_deref(),
            double_child.input_wire_fingerprint.as_deref(),
        );
        assert_rpc_input_bytes(cell, child.input_wire_bytes, double_child.input_wire_bytes);
        parse_perf_instructions(&double_stderr)
            .or_else(|| parse_callgrind_instructions(&double_stderr))
            .map(|second| {
                assert!(
                    second >= first,
                    "cell {cell} differential instructions underflow: first={first} second={second}"
                );
                InstructionTotal {
                    total: second - first,
                    method: tool.method,
                }
            })
    } else {
        first.map(|total| InstructionTotal {
            total,
            method: "whole_process_legacy",
        })
    };
    // Syscalls need a second run under strace (perf stat -e syscalls
    // counts entry+exit pairs inconsistently across kernels). The locks
    // metric is parsed from the same output: no extra run.
    let (syscalls, locks) = if tools.strace {
        let sout = std::process::Command::new("strace")
            .env("LC_ALL", "C")
            .arg("-c")
            .arg("-f")
            .arg(exe)
            .arg("run-cell")
            .arg(cell)
            .arg("--iters")
            .arg(iters.to_string())
            .output()
            .expect("spawn strace");
        if sout.status.success() {
            let text = String::from_utf8_lossy(&sout.stderr);
            parse_strace_summary(&text)
                .map_or((None, None), |(calls, futex)| (Some(calls), Some(futex)))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    (child, instructions, syscalls, locks)
}

fn run_matrix(cells: &[&str], iters: u64, repeats: u32) -> Report {
    let exe = std::env::current_exe().expect("current exe");
    let tools = probe_tools();
    let registry: std::collections::HashMap<_, _> = all_cells()
        .into_iter()
        .map(|(id, kind, codec)| (id, (kind, codec)))
        .collect();
    let mut out = Vec::new();
    for cell in cells {
        let (kind, codec) = registry
            .get(cell)
            .unwrap_or_else(|| panic!("unknown cell {cell}"));
        let cell_iters = if kind == &"rpc" {
            iters.min(200)
        } else if blob::is_blob_cell(cell) {
            match blob::blob_size_of(cell) {
                Some(size) => size.matrix_iters(iters),
                None => iters,
            }
        } else {
            iters
        };
        let mut allocs = Vec::new();
        let mut alloc_bytes = Vec::new();
        let mut walls = Vec::new();
        let mut instrs = Vec::new();
        let mut syscalls = Vec::new();
        let mut locks = Vec::new();
        let mut copies = Vec::new();
        let mut instruction_method: Option<&'static str> = None;
        let mut input_wire_fingerprint: Option<String> = None;
        let mut input_wire_bytes: Option<u64> = None;
        let mut fresh_encode_profile: Option<String> = None;
        for _ in 0..repeats {
            let (child, instr, sys, futex) = run_child(&exe, cell, cell_iters, &tools);
            assert_eq!(child.iters, cell_iters);
            require_fresh_encode_profile(cell, child.fresh_encode_profile.as_deref());
            fresh_encode_profile.clone_from(&child.fresh_encode_profile);
            #[cfg(feature = "bridge")]
            if cell.starts_with("codec.adoption.bridge.") {
                pbrs_adoption_corpus::bridge::require_matching_input(
                    child.input_wire_fingerprint.as_deref(),
                    child.input_wire_fingerprint.as_deref(),
                );
            }
            if cell.starts_with("codec.adoption.")
                || cell.starts_with("rpc.adoption.")
                || cell.starts_with("rpc.tonic_transport.")
            {
                assert!(
                    child.input_wire_fingerprint.is_some(),
                    "adoption input fingerprint missing"
                );
                if input_wire_fingerprint.is_some() {
                    assert_adoption_input(
                        cell,
                        input_wire_fingerprint.as_deref(),
                        child.input_wire_fingerprint.as_deref(),
                    );
                }
                input_wire_fingerprint.clone_from(&child.input_wire_fingerprint);
            }
            if cell.starts_with("rpc.adoption.") || cell.starts_with("rpc.tonic_transport.") {
                assert_rpc_input_bytes(cell, child.input_wire_bytes, child.input_wire_bytes);
                if input_wire_bytes.is_some() {
                    assert_rpc_input_bytes(cell, input_wire_bytes, child.input_wire_bytes);
                }
                input_wire_bytes = child.input_wire_bytes;
            }
            allocs.push(child.allocs as f64 / cell_iters as f64);
            alloc_bytes.push(child.alloc_bytes as f64 / cell_iters as f64);
            walls.push(child.wall_ns as f64 / cell_iters as f64);
            if let Some(c) = child.copy_counts {
                copies.push(c);
            }
            if let Some(v) = instr {
                instruction_method = Some(v.method);
                instrs.push(v.total / cell_iters as f64);
            }
            if let Some(v) = sys {
                syscalls.push(v / cell_iters as f64);
            }
            if let Some(v) = futex {
                locks.push(v / cell_iters as f64);
            }
        }
        // Codec allocation counts must be bit-exact across repeats;
        // anything else is nondeterminism in the cell, not noise. LB
        // picks are pure in-memory decisions with the same bar. RPC
        // cells legitimately jitter by ~1 allocation (ephemeral port
        // digits, hash seeds), so they report the median instead.
        let alloc_exact = allocs.windows(2).all(|w| w[0] == w[1]);
        let bytes_exact = alloc_bytes.windows(2).all(|w| w[0] == w[1]);
        if kind == &"codec" || kind == &"lb" {
            assert!(
                alloc_exact && bytes_exact,
                "cell {cell} allocations vary across repeats: {allocs:?} / {alloc_bytes:?}"
            );
        } else if !(alloc_exact && bytes_exact) {
            eprintln!("note: cell {cell} allocs vary across repeats, using median");
        }
        let (alloc_metric, bytes_metric) = if kind == &"codec" || kind == &"lb" {
            (
                Metric::measured(allocs[0], "heap allocs per op (exact)"),
                Metric::measured(alloc_bytes[0], "heap bytes per op (exact)"),
            )
        } else {
            (
                Metric::measured(median(allocs), "heap allocs per RPC (median)"),
                Metric::measured(median(alloc_bytes), "heap bytes per RPC (median)"),
            )
        };
        let complete_instructions = instrs.len() == repeats as usize;
        out.push(CellResult {
            id: cell.to_string(),
            kind: kind.to_string(),
            codec: codec.to_string(),
            iters: cell_iters,
            repeats,
            input_wire_fingerprint,
            input_wire_bytes,
            fresh_encode_profile,
            instructions: if !complete_instructions {
                Metric::not_run(if tools.perf || tools.valgrind {
                    "instruction counter output missing or invalid in one or more repeats"
                } else {
                    "no perf or valgrind on PATH"
                })
            } else {
                Metric::measured(median(instrs), "retired/callgrind-ir per op")
            },
            instruction_method: if complete_instructions {
                instruction_method.unwrap_or("not_run")
            } else {
                "not_run"
            }
            .to_owned(),
            allocs: alloc_metric,
            alloc_bytes: bytes_metric,
            syscalls: if syscalls.len() != repeats as usize {
                Metric::not_run(if tools.strace {
                    "strace failed or summary was invalid in one or more repeats"
                } else {
                    "no strace on PATH"
                })
            } else {
                Metric::measured(median(syscalls), "syscalls per op")
            },
            locks: if locks.len() != repeats as usize {
                Metric::not_run(if tools.strace {
                    "strace failed or summary was invalid in one or more repeats"
                } else {
                    "no strace on PATH"
                })
            } else {
                Metric::measured(
                    median(locks),
                    "futex-family syscalls per op (includes wakes)",
                )
            },
            wall_ns: Metric::measured(median(walls.clone()), "ns per op (secondary)"),
            wall_cv: wall_cv(&walls),
            copy_counts: if copies.is_empty() {
                None
            } else {
                Some(copy_medians(&copies, cell_iters, repeats as usize))
            },
        });
    }
    Report {
        schema: SCHEMA.to_owned(),
        host: host_info(),
        devloop_commit: git_commit(),
        cells: out,
    }
}

// ---------------------------------------------------------------------------
// Baseline comparison with scoreboard thresholds: instructions or
// allocations fall ≥2% on targeted cells; no primary cell regresses
// >1% (2% for RPC cells). Exits nonzero on regression; not_run never
// passes or fails, it just skips.

fn metric_value(m: &Metric) -> Option<f64> {
    match m {
        Metric::Measured { value, .. } => Some(*value),
        Metric::NotRun { .. } => None,
    }
}

fn compare_reports(baseline: &Report, current: &Report, rpc: bool) -> bool {
    assert_eq!(baseline.schema, current.schema, "schema mismatch");
    let mut base = std::collections::HashMap::new();
    let mut current_ids = std::collections::HashSet::new();
    let mut valid = true;
    for cell in &baseline.cells {
        if base.insert(cell.id.as_str(), cell).is_some() {
            println!("{}: INCOMPARABLE duplicate baseline cell ID", cell.id);
            valid = false;
        }
    }
    for cell in &current.cells {
        if !current_ids.insert(cell.id.as_str()) {
            println!("{}: INCOMPARABLE duplicate current cell ID", cell.id);
            valid = false;
        }
    }
    for (side, report) in [("baseline", baseline), ("current", current)] {
        for cell in &report.cells {
            for (field, value) in [
                ("id", cell.id.as_str()),
                ("kind", cell.kind.as_str()),
                ("codec", cell.codec.as_str()),
            ] {
                if value.trim().is_empty() {
                    println!("{}: INCOMPARABLE invalid {side} {field}", cell.id);
                    valid = false;
                }
            }
            if (cell.id.starts_with("codec.adoption.")
                || cell.id.starts_with("rpc.adoption.")
                || cell.id.starts_with("rpc.tonic_transport."))
                && cell
                    .input_wire_fingerprint
                    .as_deref()
                    .is_some_and(|value| value.trim().is_empty())
            {
                println!("{}: INCOMPARABLE blank {side} input fingerprint", cell.id);
                valid = false;
            }
            if cell.iters == 0 || cell.repeats == 0 {
                println!(
                    "{}: INCOMPARABLE invalid {side} sample counts iters={} repeats={}",
                    cell.id, cell.iters, cell.repeats
                );
                valid = false;
            }
            for (name, metric) in [
                ("instructions", &cell.instructions),
                ("allocs", &cell.allocs),
                ("alloc_bytes", &cell.alloc_bytes),
                ("syscalls", &cell.syscalls),
                ("locks", &cell.locks),
                ("wall_ns", &cell.wall_ns),
            ] {
                if let Metric::Measured { value, .. } = metric
                    && (!value.is_finite() || *value < 0.0)
                {
                    println!(
                        "{} {name}: INCOMPARABLE invalid {side} value {value:e}",
                        cell.id
                    );
                    valid = false;
                }
            }
        }
    }
    if !valid {
        return false;
    }
    if !current
        .cells
        .iter()
        .any(|cell| base.contains_key(cell.id.as_str()))
    {
        println!("INCOMPARABLE: no shared cells");
        return false;
    }
    let mut ok = true;
    for cell in &current.cells {
        let Some(old) = base.get(cell.id.as_str()) else {
            println!("{}: new cell, no baseline", cell.id);
            continue;
        };
        let mut comparable_cell = true;
        macro_rules! check_cell_field {
            ($field:ident) => {
                if old.$field != cell.$field {
                    println!(
                        "{}: INCOMPARABLE {} {:?} vs {:?}",
                        cell.id,
                        stringify!($field),
                        old.$field,
                        cell.$field
                    );
                    comparable_cell = false;
                    ok = false;
                }
            };
        }
        check_cell_field!(kind);
        check_cell_field!(codec);
        check_cell_field!(iters);
        check_cell_field!(repeats);
        if !comparable_cell {
            continue;
        }
        if old.fresh_encode_profile.is_some() || cell.fresh_encode_profile.is_some() {
            require_fresh_encode_profile(&cell.id, old.fresh_encode_profile.as_deref());
            require_fresh_encode_profile(&cell.id, cell.fresh_encode_profile.as_deref());
        }
        if cell.id.starts_with("codec.adoption.bridge.") {
            // A bridge report can be loaded by a binary without the bridge
            // feature, so validate its actual-source identity here as well.
            let first = old.input_wire_fingerprint.as_deref();
            let second = cell.input_wire_fingerprint.as_deref();
            if !first.is_some_and(|value| !value.trim().is_empty())
                || !second.is_some_and(|value| !value.trim().is_empty())
                || first != second
            {
                println!("{}: INCOMPARABLE bridge input fingerprint", cell.id);
                ok = false;
                continue;
            }
        }
        if old.input_wire_fingerprint.is_some() || cell.input_wire_fingerprint.is_some() {
            assert_adoption_input(
                &cell.id,
                old.input_wire_fingerprint.as_deref(),
                cell.input_wire_fingerprint.as_deref(),
            );
        }
        if old.input_wire_bytes.is_some() || cell.input_wire_bytes.is_some() {
            assert_rpc_input_bytes(&cell.id, old.input_wire_bytes, cell.input_wire_bytes);
        }
        for (name, before, after, thresholded) in [
            ("instructions", &old.instructions, &cell.instructions, true),
            ("allocs", &old.allocs, &cell.allocs, true),
            ("alloc_bytes", &old.alloc_bytes, &cell.alloc_bytes, true),
            ("syscalls", &old.syscalls, &cell.syscalls, true),
            ("locks", &old.locks, &cell.locks, true),
            ("wall_ns", &old.wall_ns, &cell.wall_ns, false),
        ] {
            let (
                Metric::Measured {
                    value: o,
                    unit: old_unit,
                },
                Metric::Measured {
                    value: n,
                    unit: new_unit,
                },
            ) = (before, after)
            else {
                // An unavailable metric remains skipped, rather than a pass.
                continue;
            };
            if old_unit.trim().is_empty() || new_unit.trim().is_empty() || old_unit != new_unit {
                println!(
                    "{} {name}: INCOMPARABLE units {old_unit:?} vs {new_unit:?}",
                    cell.id
                );
                ok = false;
                continue;
            }
            if name == "instructions"
                && (old.instruction_method.trim().is_empty()
                    || old.instruction_method == "not_run"
                    || old.instruction_method != cell.instruction_method)
            {
                println!(
                    "{} {name}: INCOMPARABLE instruction methods {:?} vs {:?}",
                    cell.id, old.instruction_method, cell.instruction_method
                );
                ok = false;
                continue;
            }
            // Wall time is retained as a secondary observation; it is not a
            // thresholded relative comparison in this command.
            if !thresholded {
                continue;
            }
            if *o == 0.0 {
                if *n > 0.0 {
                    println!(
                        "{} {name}: REGRESSED {o:e} -> {n:e} (zero baseline)",
                        cell.id
                    );
                    ok = false;
                }
                continue;
            }
            let delta = (n - o) / o;
            let limit = if rpc || cell.kind == "rpc" {
                0.02
            } else {
                0.01
            };
            let improved = delta < 0.0;
            let regressed = delta > limit;
            if regressed {
                println!(
                    "{} {name}: REGRESSED {o:e} -> {n:e} ({:+.2}%, limit {:.0}%)",
                    cell.id,
                    delta * 100.0,
                    limit * 100.0
                );
                ok = false;
            } else if improved && delta.abs() >= 0.02 {
                println!(
                    "{} {name}: improved {o:e} -> {n:e} ({:+.2}%)",
                    cell.id,
                    delta * 100.0
                );
            }
        }
    }
    ok
}

fn cmd_list() {
    for (id, kind, codec) in all_cells() {
        println!("{id} {kind} {codec}");
    }
}

fn cmd_run_cell(args: &[String]) {
    let mut id: Option<String> = None;
    let mut iters = 1000u64;
    let mut prepare_iters: Option<u64> = None;
    let mut warmup = 100u64;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--iters" => {
                iters = args[i + 1].parse().expect("--iters N");
                i += 2;
            }
            "--warmup" => {
                warmup = args[i + 1].parse().expect("--warmup N");
                i += 2;
            }
            "--prepare-iters" => {
                prepare_iters = Some(args[i + 1].parse().expect("--prepare-iters N"));
                i += 2;
            }
            other if id.is_none() => {
                id = Some(other.to_owned());
                i += 1;
            }
            other => panic!("unexpected arg {other}"),
        }
    }
    let id = id.expect("run-cell <id>");
    #[cfg(feature = "bridge")]
    if id.starts_with("codec.adoption.bridge.") {
        run_adoption_bridge_cell(&id, iters, warmup);
        return;
    }
    if blob::is_blob_cell(&id) {
        run_blob_cell(&id, iters, warmup);
    } else if id.starts_with("codec.adoption.") {
        run_adoption_codec_cell(&id, iters, warmup);
    } else if id.starts_with("codec.") {
        run_codec_cell(&id, iters, warmup, prepare_iters.unwrap_or(iters));
    } else if id.starts_with("lb.") {
        // Single-threaded: worker parking would pollute the locks metric.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            match id.as_str() {
                "lb.pick_first.pick" => lb_pick_first_pick(iters).await,
                "lb.round_robin.pick" => lb_round_robin_pick(iters).await,
                "lb.weighted_round_robin.pick" => lb_weighted_round_robin_pick(iters).await,
                "lb.ring_hash.pick" => lb_ring_hash_pick(iters).await,
                "lb.least_request.pick" => lb_least_request_pick(iters).await,
                "lb.priority.pick" => lb_priority_pick(iters).await,
                "lb.outlier_detection.pick" => lb_outlier_detection_pick(iters).await,
                "lb.random_subsetting_experimental.pick" => lb_random_subsetting_pick(iters).await,
                "lb.weighted_round_robin.report_and_pick" => lb_report_and_pick(iters).await,
                _ => panic!("unknown lb cell {id}"),
            }
        });
    } else if id.starts_with("rpc.tonic_transport.") {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tonic transport runtime");
        rt.block_on(tonic_transport_rpc::run(&id, iters, warmup));
    } else if id.starts_with("rpc.adoption.") {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("adoption runtime");
        rt.block_on(adoption_rpc::run(&id, iters, warmup));
    } else if id.starts_with("rpc.") {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let payload = rpc_payload();
        rt.block_on(async {
            match id.as_str() {
                "rpc.pbrs.unary" => rpc_pbrs_unary(iters, &payload).await,
                "rpc.pbrs.server_stream" => rpc_pbrs_server_stream(iters, &payload).await,
                "rpc.pbrs.unary_compressed" => rpc_pbrs_unary_compressed(iters).await,
                "rpc.pbrs.server_stream_compressed" => {
                    rpc_pbrs_server_stream_compressed(iters).await
                }
                "rpc.prost.unary" => rpc_prost_unary(iters, &payload).await,
                "rpc.prost.server_stream" => rpc_prost_server_stream(iters, &payload).await,
                "rpc.tonic_prost.unary" => rpc_tonic_unary(iters, &payload).await,
                "rpc.tonic_prost.server_stream" => rpc_tonic_server_stream(iters, &payload).await,
                "rpc.tonic.unary" => rpc_tonic_unary(iters, &payload).await,
                "rpc.tonic.server_stream" => rpc_tonic_server_stream(iters, &payload).await,
                _ => panic!("unknown rpc cell {id}"),
            }
        });
    } else {
        panic!("unknown cell {id}");
    }
}

fn cmd_run(args: &[String]) {
    let mut cells: Option<String> = None;
    let mut iters = 2000u64;
    let mut repeats = 3u32;
    let mut out: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cells" => {
                cells = Some(args[i + 1].clone());
                i += 2;
            }
            "--iters" => {
                iters = args[i + 1].parse().expect("--iters N");
                i += 2;
            }
            "--repeats" => {
                repeats = args[i + 1].parse().expect("--repeats N");
                i += 2;
            }
            "--out" => {
                out = Some(args[i + 1].clone());
                i += 2;
            }
            other => panic!("unexpected arg {other}"),
        }
    }
    let all: Vec<String> = all_cells()
        .into_iter()
        .map(|(id, _, _)| id.to_owned())
        .collect();
    let wanted: Vec<&str> = match &cells {
        Some(list) => list.split(',').collect(),
        None => all.iter().map(String::as_str).collect(),
    };
    let report = run_matrix(&wanted, iters, repeats);
    let json = serde_json::to_string_pretty(&report).expect("report json");
    match out {
        Some(path) => std::fs::write(&path, format!("{json}\n")).expect("write report"),
        None => println!("{json}"),
    }
}

fn cmd_compare(args: &[String]) {
    let mut baseline: Option<String> = None;
    let mut current: Option<String> = None;
    let mut budget: Option<String> = None;
    let mut rpc = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--baseline" => {
                baseline = Some(args[i + 1].clone());
                i += 2;
            }
            "--current" => {
                current = Some(args[i + 1].clone());
                i += 2;
            }
            "--budget" => {
                budget = Some(args[i + 1].clone());
                i += 2;
            }
            "--rpc" => {
                rpc = true;
                i += 1;
            }
            other => panic!("unexpected arg {other}"),
        }
    }
    let baseline = baseline.expect("--baseline FILE");
    let base: Report =
        serde_json::from_str(&std::fs::read_to_string(&baseline).expect("read baseline"))
            .expect("parse baseline");
    let current: Report = match current {
        Some(path) => serde_json::from_str(&std::fs::read_to_string(&path).expect("read current"))
            .expect("parse current"),
        None => {
            let stdin = std::io::read_to_string(std::io::stdin()).expect("read stdin");
            serde_json::from_str(&stdin).expect("parse stdin")
        }
    };
    let mut ok = compare_reports(&base, &current, rpc);
    if let Some(path) = budget {
        ok &= check_budgets(&path, &current);
    }
    if !ok {
        std::process::exit(1);
    }
}

/// Absolute per-cell budgets (CH-10).
///
/// Unlike base-vs-head comparison, budgets set explicit ceilings for
/// allocation counts and the process-wide futex syscall rate. The latter
/// includes overhead and is not a count of blocking waits. Instructions
/// remain relative; wall is recorded for inspection. `not_run` skips.
#[derive(Debug, serde::Deserialize)]
struct BudgetFile {
    schema: String,
    cells: std::collections::HashMap<String, CellBudget>,
}

/// Ceilings per metric; absent entries are unbudgeted.
#[derive(Debug, serde::Deserialize)]
struct CellBudget {
    #[serde(default)]
    allocs: Option<f64>,
    #[serde(default)]
    locks: Option<f64>,
}

fn check_budgets(path: &str, current: &Report) -> bool {
    let file: BudgetFile =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read budget"))
            .expect("parse budget");
    assert_eq!(file.schema, "devloop-budget/1", "budget schema mismatch");
    let mut ok = true;
    for cell in &current.cells {
        let Some(budget) = file.cells.get(&cell.id) else {
            continue;
        };
        for (name, metric, ceiling) in [
            ("allocs", &cell.allocs, budget.allocs),
            ("locks", &cell.locks, budget.locks),
        ] {
            let (Some(value), Some(ceiling)) = (metric_value(metric), ceiling) else {
                continue;
            };
            if value > ceiling {
                println!(
                    "{} {name}: BUDGET EXCEEDED {value:e} > {ceiling:e}",
                    cell.id,
                );
                ok = false;
            }
        }
    }
    ok
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprint!("{}", usage());
        std::process::exit(2);
    }
    match args[1].as_str() {
        "list" => cmd_list(),
        #[cfg(feature = "bridge")]
        "bridge-inventory" => println!(
            "{}",
            serde_json::to_string_pretty(&pbrs_adoption_corpus::bridge::inventory()).unwrap()
        ),
        "run-cell" => cmd_run_cell(&args[2..]),
        "run" => cmd_run(&args[2..]),
        "compare" => cmd_compare(&args[2..]),
        "sizes" => blob::print_sizes(),
        "scheduler-check" => scheduler_rpc::run(),
        "map-transports" => {
            let iters = match &args[2..] {
                [] => Some(0),
                [flag, n] if flag == "--iters" => n.parse::<u64>().ok(),
                _ => None,
            };
            let Some(iters) = iters else {
                eprint!("{}", usage());
                std::process::exit(2);
            };
            println!("{}", adoption_rpc::map_transports::compare(iters));
        }
        _ => {
            eprint!("{}", usage());
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod input_tests {
    use super::{
        ChildOutput, CopyCountsJson, CopyCountsMed, Duration, Metric, Report,
        assert_adoption_input, assert_rpc_input_bytes, child_json, child_json_with_input_bytes,
        compare_reports, copy_medians,
    };

    #[test]
    fn copy_medians_keep_native_shared_segments_and_bytes_per_operation() {
        let shared = [9, 1, 4, 3].map(|segments| CopyCountsJson {
            shared_segments: Some(segments),
            shared_bytes: Some(segments * 65_536),
            ..CopyCountsJson::default()
        });
        let aggregate = copy_medians(&shared, 2, shared.len());
        assert_eq!(aggregate.shared_segments, Some(1.75));
        assert_eq!(aggregate.shared_bytes, Some(114_688.0));

        let owned = CopyCountsJson {
            encode_bytes: 2 * 65_536,
            shared_segments: Some(0),
            shared_bytes: Some(0),
            ..CopyCountsJson::default()
        };
        let aggregate = copy_medians(&[owned], 2, 1);
        assert_eq!(aggregate.encode_bytes, 65_536.0);
        let json = serde_json::to_value(aggregate).unwrap();
        assert_eq!(json["shared_segments"], 0.0);
        assert_eq!(json["shared_bytes"], 0.0);
    }

    #[test]
    fn historical_copy_reports_leave_unmeasured_shared_counters_absent() {
        let legacy_child = serde_json::to_value(CopyCountsJson::default()).unwrap();
        assert!(legacy_child.get("shared_segments").is_none());
        let legacy_child: CopyCountsJson = serde_json::from_value(legacy_child).unwrap();
        let measured = CopyCountsJson {
            shared_segments: Some(1),
            shared_bytes: Some(65_536),
            ..CopyCountsJson::default()
        };
        for aggregate in [
            copy_medians(&[legacy_child, measured.clone()], 1, 2),
            copy_medians(&[measured], 1, 2),
        ] {
            let json = serde_json::to_value(aggregate).unwrap();
            assert!(json.get("shared_segments").is_none());
            assert!(json.get("shared_bytes").is_none());
            let legacy_aggregate: CopyCountsMed = serde_json::from_value(json).unwrap();
            assert_eq!(legacy_aggregate.shared_segments, None);
            assert_eq!(legacy_aggregate.shared_bytes, None);
        }
    }

    #[test]
    fn codec_preparation_builds_only_the_selected_fresh_pool() {
        let rounds = 4;
        for (cell, expected) in [
            ("codec.pbrs.small_empty_encode", [0, 0, 0]),
            ("codec.pbrs.small_id_encode", [0, 0, 0]),
            ("codec.pbrs.small_id_decode", [0, 0, 0]),
            ("codec.prost.small_empty_decode", [0, 0, 0]),
            ("codec.v4.cached_encode", [0, 0, 0]),
            ("codec.pbrs.fresh_encode", [rounds, 0, 0]),
            ("codec.prost.fresh_encode", [0, rounds, 0]),
            ("codec.v4.fresh_encode", [0, 0, rounds]),
        ] {
            let case = super::CodecCase::prepare(cell, rounds as u64);
            let pools = [
                (case.pbrs_fresh.len(), case.pbrs_fresh.capacity()),
                (case.prost_fresh.len(), case.prost_fresh.capacity()),
                (case.v4_fresh.len(), case.v4_fresh.capacity()),
            ];
            for ((len, capacity), expected) in pools.into_iter().zip(expected) {
                assert_eq!(len, expected, "{cell} fresh pool length");
                if expected == 0 {
                    assert_eq!(capacity, 0, "{cell} unused fresh pool capacity");
                }
            }
        }
    }

    #[test]
    fn fresh_encode_children_report_the_object_lifecycle() {
        for cell in [
            "codec.pbrs.fresh_encode",
            "codec.prost.fresh_encode",
            "codec.v4.fresh_encode",
        ] {
            let child: ChildOutput =
                serde_json::from_str(&child_json(cell, 4, 0, 0, Duration::ZERO)).unwrap();
            assert_eq!(
                child.fresh_encode_profile.as_deref(),
                Some(super::FRESH_ENCODE_PROFILE)
            );
            super::require_fresh_encode_profile(cell, child.fresh_encode_profile.as_deref());
            for invalid in [None, Some("reused-warmup-objects")] {
                assert!(
                    std::panic::catch_unwind(|| {
                        super::require_fresh_encode_profile(cell, invalid);
                    })
                    .is_err()
                );
            }
        }
        let other: ChildOutput = serde_json::from_str(&child_json(
            "codec.pbrs.cached_encode",
            4,
            0,
            0,
            Duration::ZERO,
        ))
        .unwrap();
        assert!(other.fresh_encode_profile.is_none());
    }

    #[test]
    fn fresh_encode_comparisons_reject_mixed_object_lifecycles() {
        for cell in [
            "codec.pbrs.fresh_encode",
            "codec.prost.fresh_encode",
            "codec.v4.fresh_encode",
        ] {
            let mut legacy = report(None);
            legacy.cells[0].id = cell.to_owned();
            let mut current = legacy.clone();
            current.cells[0].fresh_encode_profile = Some(super::FRESH_ENCODE_PROFILE.to_owned());
            assert!(compare_reports(&legacy, &legacy, false));
            assert!(compare_reports(&current, &current, false));
            assert!(
                std::panic::catch_unwind(|| compare_reports(&legacy, &current, false)).is_err()
            );
            assert!(
                std::panic::catch_unwind(|| compare_reports(&current, &legacy, false)).is_err()
            );
            let mut unknown = current.clone();
            unknown.cells[0].fresh_encode_profile = Some("unknown".to_owned());
            assert!(
                std::panic::catch_unwind(|| compare_reports(&current, &unknown, false)).is_err()
            );
        }
    }

    #[test]
    fn measured_metric_deserializes_from_value_with_tiny_numbers() {
        for number in [0.0, 0.000_001, f64::from_bits(1), 1.0 + f64::EPSILON] {
            let value = serde_json::json!({"data": {"value": number, "unit": "per op"}, "status": "measured"});
            let metric: Metric = serde_json::from_value(value).unwrap();
            match metric {
                Metric::Measured { value, unit } => {
                    assert_eq!(value.to_bits(), number.to_bits());
                    assert_eq!(unit, "per op");
                }
                Metric::NotRun { .. } => panic!("measured metric became not_run"),
            }
        }
    }

    fn report(fingerprint: Option<&str>) -> Report {
        let metric = serde_json::json!({"status": "not_run", "data": {"reason": "test"}});
        let mut report = serde_json::json!({
            "schema": "devloop/1", "devloop_commit": "test",
            "host": {"os": "test", "arch": "test", "cpu": "test", "rustc": "test",
                     "perf": false, "strace": false, "valgrind": false},
            "cells": [{
                "id": "codec.adoption.pbrs.maps.n8.read_all", "kind": "codec", "codec": "pbrs",
                "iters": 16, "repeats": 3, "instructions": metric,
                "allocs": metric, "alloc_bytes": metric, "syscalls": metric, "wall_ns": metric,
                "wall_cv": null,
            }],
        });
        if let Some(value) = fingerprint {
            report["cells"][0]["input_wire_fingerprint"] = value.into();
        }
        serde_json::from_value(report).unwrap()
    }

    #[test]
    fn comparison_rejects_nonfinite_values_even_if_other_side_is_not_run() {
        let missing = report(None);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut invalid = missing.clone();
            invalid.cells[0].locks = Metric::measured(value, "test");
            assert!(!compare_reports(&invalid, &missing, false));
            assert!(!compare_reports(&missing, &invalid, false));
        }
    }

    #[test]
    fn report_comparison_accepts_matching_inputs_and_readable_legacy_reports() {
        assert!(compare_reports(
            &report(Some("same")),
            &report(Some("same")),
            false
        ));
        let legacy = report(None);
        assert!(legacy.cells[0].input_wire_fingerprint.is_none());
        assert_eq!(legacy.cells[0].instruction_method, "whole_process_legacy");
        assert!(compare_reports(&legacy, &legacy, false));
    }

    #[test]
    fn report_comparison_rejects_missing_or_unequal_inputs_in_either_direction() {
        for (first, second) in [
            (None, Some("same")),
            (Some("same"), None),
            (Some("first"), Some("second")),
        ] {
            assert!(
                std::panic::catch_unwind(|| {
                    compare_reports(&report(first), &report(second), false)
                })
                .is_err()
            );
        }
    }

    #[test]
    fn differential_collection_rejects_every_missing_fingerprint_combination() {
        for (first, second) in [(None, None), (None, Some("same")), (Some("same"), None)] {
            assert!(
                std::panic::catch_unwind(|| {
                    assert_adoption_input("codec.adoption.pbrs.maps.n8.read_all", first, second);
                })
                .is_err()
            );
        }
    }

    #[test]
    fn matching_input_and_legacy_non_adoption_cells_are_accepted() {
        assert_adoption_input(
            "codec.adoption.pbrs.maps.n8.read_all",
            Some("same"),
            Some("same"),
        );
        assert_adoption_input("rpc.pbrs.unary", None, None);
    }

    #[test]
    fn rpc_identity_guards_cover_every_map_profile_and_shape() {
        let mut checked = 0;
        for (id, _, _) in crate::adoption_rpc::cells()
            .into_iter()
            .chain(crate::tonic_transport_rpc::cells())
            .filter(|cell| cell.0.contains(".maps."))
        {
            assert_adoption_input(id, Some("prepared"), Some("prepared"));
            assert_rpc_input_bytes(id, Some(19), Some(19));
            for (a, b) in [
                (None, None),
                (Some("prepared"), None),
                (None, Some("prepared")),
                (Some("prepared"), Some("changed")),
            ] {
                assert!(std::panic::catch_unwind(|| assert_adoption_input(id, a, b)).is_err());
            }
            for (a, b) in [
                (None, None),
                (Some(19), None),
                (None, Some(19)),
                (Some(19), Some(20)),
            ] {
                assert!(std::panic::catch_unwind(|| assert_rpc_input_bytes(id, a, b)).is_err());
            }
            checked += 1;
        }
        assert_eq!(checked, 48);
    }

    #[test]
    fn rpc_input_length_survives_child_json_and_old_reports_remain_readable() {
        let child: ChildOutput = serde_json::from_str(&child_json_with_input_bytes(
            "rpc.adoption.native_pbrs.maps.n8.unary",
            1,
            0,
            0,
            Duration::ZERO,
            Some("prepared".into()),
            Some(19),
        ))
        .unwrap();
        assert_eq!(child.input_wire_fingerprint.as_deref(), Some("prepared"));
        assert_eq!(child.input_wire_bytes, Some(19));
        let old: ChildOutput =
            serde_json::from_str(&child_json("rpc.pbrs.unary", 1, 0, 0, Duration::ZERO)).unwrap();
        assert!(old.input_wire_bytes.is_none());
        let legacy = report(None);
        assert!(legacy.cells[0].input_wire_bytes.is_none());
        assert!(compare_reports(&legacy, &legacy, false));
    }

    #[test]
    fn rpc_report_comparison_rejects_missing_or_changed_prepared_inputs() {
        let rpc_report = |fingerprint: Option<&str>, length: Option<u64>| {
            let mut value = report(fingerprint);
            value.cells[0].id = "rpc.adoption.native_pbrs.maps.n8.unary".into();
            value.cells[0].input_wire_bytes = length;
            value
        };
        let same = rpc_report(Some("prepared"), Some(19));
        assert!(compare_reports(&same, &same, false));
        for (first, second) in [
            (rpc_report(Some("prepared"), None), same.clone()),
            (same.clone(), rpc_report(Some("prepared"), None)),
            (rpc_report(Some("prepared"), Some(20)), same.clone()),
            (rpc_report(None, Some(19)), same.clone()),
            (same.clone(), rpc_report(None, Some(19))),
        ] {
            assert!(std::panic::catch_unwind(|| compare_reports(&first, &second, false)).is_err());
        }
    }

    #[test]
    #[should_panic(expected = "adoption input fingerprint differs")]
    fn different_inputs_reject_differential_counts() {
        assert_adoption_input(
            "codec.adoption.pbrs.maps.n8.read_all",
            Some("first"),
            Some("second"),
        );
    }

    #[test]
    #[should_panic(expected = "adoption input fingerprint missing")]
    fn missing_input_identifier_rejects_differential_counts() {
        assert_adoption_input("codec.adoption.pbrs.maps.n8.read_all", None, Some("second"));
    }
}

#[cfg(all(test, feature = "bridge"))]
mod bridge_registration_tests {
    use super::*;

    #[test]
    fn opt_in_registry_appends_all_actual_bridge_cells() {
        let cells = all_cells();
        let ids: std::collections::HashSet<_> = cells.iter().map(|row| row.0).collect();
        assert_eq!(ids.len(), cells.len(), "duplicate public cell ID");
        let (original, bridge) = cells.split_at(cells.len() - 336);
        assert!(
            original
                .iter()
                .all(|row| !row.0.starts_with("codec.adoption.bridge."))
        );
        assert_eq!(
            bridge.iter().map(|row| row.0).collect::<Vec<_>>(),
            pbrs_adoption_corpus::bridge::CELLS
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn bridge_collector_rejects_empty_missing_and_unequal_identities() {
        let id = "codec.adoption.bridge.prost_to_pbrs.sparse.v0.api_only";
        for (first, second) in [
            (None, None),
            (Some(""), Some("")),
            (Some("first"), Some("second")),
        ] {
            assert!(std::panic::catch_unwind(|| assert_adoption_input(id, first, second)).is_err());
        }
        assert_adoption_input(id, Some("same"), Some("same"));
    }

    #[test]
    fn map_dispatch_rejects_before_zero_iteration_timing() {
        for cell in pbrs_adoption_corpus::bridge::CELLS {
            if matches!(
                cell.specimen,
                pbrs_adoption_corpus::bridge::Specimen::Maps(_)
            ) {
                assert!(
                    std::panic::catch_unwind(|| run_adoption_bridge_cell(cell.id, 0, 0)).is_err()
                );
            }
        }
    }
}
