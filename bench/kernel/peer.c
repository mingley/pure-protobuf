// Same input, field walk, ownership and operation boundaries as driver.rs.
#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef UPB_ENABLE_FASTTABLE
#include "google/protobuf/descriptor.upb.h"
#include "upb/message/accessors.h"
#include "upb/message/array.h"
#include "upb/message/compare.h"
#include "upb/message/copy.h"
#include "upb/mini_descriptor/decode.h"
#include "upb/reflection/def.h"
#include "upb/wire/decode.h"
#include "upb/wire/encode.h"
#else
#include "upb/upb.h"
#endif

#ifdef COUNT
static uint64_t calls, requested;

static void* account(upb_alloc* a, void* ptr, size_t old, size_t size,
                     size_t* actual) {
  (void)a;
  if (size) {
    calls++;
    requested += size;
  }
  return upb_alloc_global.func(&upb_alloc_global, ptr, old, size, actual);
}

static upb_Arena* fresh(void) {
  static upb_alloc alloc = {account};
  return upb_Arena_Init(NULL, 0, &alloc);
}
#else
#ifdef REUSE
// An application that knows its messages are short-lived can lend each arena
// the same block, so that small messages need no allocator.
static _Alignas(16) char block[65536];
#define fresh() upb_Arena_Init(block, sizeof block, &upb_alloc_global)
#else
#define fresh upb_Arena_New
#endif

static uint64_t now(clockid_t clock) {
  struct timespec t;
  if (clock_gettime(clock, &t)) abort();
  return UINT64_C(1000000000) * t.tv_sec + t.tv_nsec;
}

static int order(const void* lhs, const void* rhs) {
  uint64_t a = *(const uint64_t*)lhs, b = *(const uint64_t*)rhs;
  return (a > b) - (a < b);
}
#endif

static size_t read_file(const char* name, char* buf, size_t cap) {
  FILE* f = fopen(name, "rb");
  if (!f) abort();
  size_t len = fread(buf, 1, cap, f);
  if (ferror(f) || len == cap || fclose(f)) abort();
  return len;
}

static const upb_MiniTable* table;
static const upb_MiniTableField* fields[3];
// The fields that the record edits change: one of the message itself, a
// child and one or two of that child's fields.
static const upb_MiniTableField* edits[4];
static const upb_MiniTable* child_table;
// The fields that `edit_all` changes in order: a value of the message, of a
// child or of each message in a list, or of a child of those. A list of
// other values gets one more.
static const int (*all)[3];
static char wire[65536];
static size_t wire_len;
static const upb_Message* source;

static upb_Message* parse(upb_Arena* arena) {
  upb_Message* msg = upb_Message_New(table, arena);
  if (upb_Decode(wire, wire_len, msg, table, NULL,
                 kUpb_DecodeOption_CheckRequired, arena) != kUpb_DecodeStatus_Ok)
    abort();
  return msg;
}

static uint64_t bytes(upb_StringView s) {
  uint64_t sum = s.size;
  for (size_t i = 0; i < s.size; ++i) sum += (unsigned char)s.data[i];
  return sum;
}

static uint64_t scan(const upb_Message* msg) {
  uint64_t sum = bytes(upb_Message_GetString(msg, fields[2], (upb_StringView){0}));
  for (int i = 0; i < 2; ++i) {
    const upb_Array* arr = upb_Message_GetArray(msg, fields[i]);
    if (!arr) continue;
    const upb_StringView* data = upb_Array_DataPtr(arr);
    for (size_t j = 0; j < upb_Array_Size(arr); ++j) sum += 1 + bytes(data[j]);
  }
  return sum;
}

static upb_StringView encode(const upb_Message* msg, upb_Arena* arena) {
  char* buf;
  size_t size;
  if (upb_Encode(msg, table, 0, arena, &buf, &size) != kUpb_EncodeStatus_Ok)
    abort();
  return upb_StringView_FromDataAndSize(buf, size);
}

// A single field read uses field1 on the Google messages or payload.body
// on the gRPC messages. Keep the lookup outside the measurement loop.
static uint64_t record_checksum(const upb_Message* msg) {
  if (fields[1]) {
    msg = upb_Message_GetMessage(msg, fields[1]);
    if (!msg) return 0;
  }
  return bytes(upb_Message_GetString(msg, fields[0], (upb_StringView){0}));
}

static void clear_first(upb_Message* msg) {
  upb_Array* values = upb_Message_GetMutableArray(msg, fields[0]);
  if (!values || !upb_Array_Size(values)) abort();
  upb_Array_Set(values, 0, (upb_MessageValue){.str_val = {"", 0}});
}

// Any type can take its value from this union.
static upb_MessageValue changed(const upb_MiniTableField* field) {
  upb_MessageValue value;
  memset(&value, 0, sizeof value);
  switch (upb_MiniTableField_CType(field)) {
    case kUpb_CType_Bytes:
    case kUpb_CType_String: value.str_val = upb_StringView_FromString("edited"); break;
    case kUpb_CType_Float: value.float_val = 7; break;
    case kUpb_CType_Double: value.double_val = 7; break;
    case kUpb_CType_Bool: value.bool_val = true; break;
    case kUpb_CType_Int64: value.int64_val = 7; break;
    case kUpb_CType_UInt64: value.uint64_val = 7; break;
    case kUpb_CType_Int32: value.int32_val = 7; break;
    default: abort();
  }
  return value;
}

static void set(upb_Message* msg, const upb_MiniTableField* field) {
  upb_MessageValue value = changed(field);
  upb_Message_SetBaseField(msg, field, &value);
}

// Generated C code knows its fields at compile time, so find them once.
struct step {
  const upb_MiniTableField* field;
  const upb_MiniTable* child;
};
static struct step steps[32][4];

static void resolve(void) {
  for (int i = 0; all[i][0]; ++i) {
    const upb_MiniTable* type = table;
    if (i == 31) abort();
    for (int j = 0; j < 3 && all[i][j]; ++j) {
      steps[i][j].field = upb_MiniTable_FindFieldByNumber(type, all[i][j]);
      if (!steps[i][j].field) abort();
      if (j < 2 && all[i][j + 1])
        type = steps[i][j].child = upb_MiniTable_SubMessage(steps[i][j].field);
    }
  }
}

static void change(upb_Message* msg, const struct step* step, upb_Arena* arena) {
  const upb_MiniTableField* field = step->field;
  const int list = upb_MiniTableField_IsArray(field);
  if (!step->child) {
    if (!list) {
      set(msg, field);
      return;
    }
    upb_Array* values = upb_Message_GetOrCreateMutableArray(msg, field, arena);
    if (!values || !upb_Array_Append(values, changed(field), arena)) abort();
    return;
  }
  if (list) {
    upb_Array* values = upb_Message_GetMutableArray(msg, field);
    size_t count = values ? upb_Array_Size(values) : 0;
    for (size_t i = 0; i < count; ++i) {
      change(upb_Array_GetMutable(values, i), step + 1, arena);
    }
  } else {
    upb_Message* child = upb_Message_GetOrCreateMutableMessage(msg, field, arena);
    if (!child) abort();
    change(child, step + 1, arena);
  }
}

static void edit_record(upb_Message* msg, int child, upb_Arena* arena) {
  if (!child) {
    set(msg, edits[0]);
    return;
  }
  upb_Message* value;
  if (upb_MiniTableField_IsArray(edits[1])) {
    value = upb_Message_New(child_table, arena);
    upb_Array* values = upb_Message_GetOrCreateMutableArray(msg, edits[1], arena);
    if (!value || !values ||
        !upb_Array_Append(values, (upb_MessageValue){.msg_val = value}, arena)) abort();
  } else {
    value = upb_Message_GetOrCreateMutableMessage(msg, edits[1], arena);
    if (!value) abort();
  }
  for (int i = 2; i < 4 && edits[i]; ++i) set(value, edits[i]);
}

enum operation { PARSE, CLONE, SCAN, PARSE_SCAN, CLONE_SCAN, PARSE_EDIT, PARSE_READ,
                 CLONE_READ, PARSE_EQ, CLONE_EQ,
                 ENCODE, FORWARD, EDIT, EDIT_CHILD, EDIT_ALL };
static const char* names[] = {"parse", "clone", "scan", "parse_scan",
                              "clone_scan", "parse_edit", "parse_read", "clone_read", "parse_eq",
                              "clone_eq", "encode", "forward", "edit", "edit_child", "edit_all"};

// An optimization barrier keeps the result observable before its arena dies.
#define observe(x) __asm__ __volatile__("" : : "r"(x) : "memory")

static void batch(enum operation op, size_t n) {
  for (size_t i = 0; i < n; ++i) {
    observe(source);
    if (op == SCAN) {
      observe(scan(source));
      continue;
    }
    upb_Arena* arena = fresh();
    if (op == PARSE_EDIT) {
      upb_Message* msg = parse(arena);
      clear_first(msg);
      observe(msg);
    } else if (op >= EDIT) {
      upb_Message* msg = parse(arena);
      if (op == EDIT_ALL) {
        for (const struct step(*path)[4] = steps; (*path)[0].field; ++path) change(msg, *path, arena);
      } else {
        edit_record(msg, op == EDIT_CHILD, arena);
      }
      upb_StringView out = encode(msg, arena);
      observe(out.data);
      observe(out.size);
    } else if (op == ENCODE || op == FORWARD) {
      const upb_Message* value = op == FORWARD ? parse(arena) : source;
      upb_StringView out = encode(value, arena);
      observe(out.data);
      observe(out.size);
    } else {
      const upb_Message* msg = (op == PARSE || op == PARSE_SCAN ||
                                op == PARSE_READ || op == PARSE_EQ)
                                   ? parse(arena)
                                   : upb_Message_DeepClone(source, table, arena);
      if (!msg) abort();
      if (op == PARSE_SCAN || op == CLONE_SCAN) {
        observe(scan(msg));
      } else if (op == PARSE_READ || op == CLONE_READ) {
        observe(record_checksum(msg));
      } else if (op == PARSE_EQ || op == CLONE_EQ) {
        if (!upb_Message_IsEqual(msg, source, table, 0)) abort();
      } else {
        observe(msg);
      }
    }
    upb_Arena_Free(arena);
  }
}

static void init_batch(char** argv, upb_Arena* owner) {
  char desc[128], expected[sizeof wire];
  size_t desc_len = read_file("table", desc, sizeof desc);
  wire_len = read_file(argv[2], wire, sizeof wire);
  size_t len = read_file(argv[3], expected, sizeof expected);
  uint64_t checksum = strtoull(argv[5], NULL, 10);
  table = upb_MiniTable_Build(desc, desc_len, owner, NULL);
  if (!table) abort();
  for (int i = 0; i < 3; ++i) {
    fields[i] = upb_MiniTable_FindFieldByNumber(table, i + 1);
    if (!fields[i]) abort();
  }
  const upb_Message* msg = parse(owner);
  for (int i = 0; i < 2; ++i) {
    if (i) msg = upb_Message_DeepClone(msg, table, owner);
    upb_StringView out = encode(msg, owner);
    if (out.size != len || (len && memcmp(out.data, expected, len)) ||
        scan(msg) != checksum) abort();
  }
}

// Build all tables once, outside the timed region. Descriptors and owned
// messages come from the same version of upb as the Rust peer.
static void init_records(char** argv, upb_DefPool* pool, upb_Arena* owner) {
  char data[65536];
  size_t size = read_file("records.pb", data, sizeof data);
  google_protobuf_FileDescriptorSet* set =
      google_protobuf_FileDescriptorSet_parse(data, size, owner);
  if (!set) abort();
  size_t count;
  const google_protobuf_FileDescriptorProto* const* files =
      google_protobuf_FileDescriptorSet_file(set, &count);
  for (size_t i = 0; i < count; ++i) {
    if (!upb_DefPool_AddFile(pool, files[i], NULL)) abort();
  }
  static const struct { const char* label; const char* name; } types[] = {
      {"gm1_proto2", "benchmarks.proto2.GoogleMessage1"},
      {"gm1_proto3", "benchmarks.proto3.GoogleMessage1"},
      {"gm2", "benchmarks.proto2.GoogleMessage2"},
      {"request", "grpc.testing.SimpleRequest"},
      {"response", "grpc.testing.SimpleResponse"},
  };
  for (size_t i = 0; i < sizeof(types) / sizeof(types[0]); ++i) {
    if (strcmp(argv[1], types[i].label)) continue;
    const upb_MessageDef* def = upb_DefPool_FindMessageByName(pool, types[i].name);
    if (!def) abort();
    table = upb_MessageDef_MiniTable(def);
    break;
  }
  if (!table) abort();
  if (!strcmp(argv[1], "request") || !strcmp(argv[1], "response")) {
    const int payload = !strcmp(argv[1], "request") ? 3 : 1;
    fields[1] = upb_MiniTable_FindFieldByNumber(table, payload);
    if (!fields[1]) abort();
    fields[0] = upb_MiniTable_FindFieldByNumber(upb_MiniTable_SubMessage(fields[1]), 2);
  } else {
    fields[0] = upb_MiniTable_FindFieldByNumber(table, 1);
  }
  if (!fields[0]) abort();
  // The message field, the child and up to two fields of the child.
  static const struct { const char* label; int numbers[4]; } changes[] = {
      {"gm1_proto2", {2, 15, 1}}, {"gm1_proto3", {2, 15, 1}},
      {"gm2", {3, 10, 11, 15}},
      {"request", {2, 3, 2}}, {"response", {2, 1, 2}},
  };
  for (size_t i = 0; i < sizeof(changes) / sizeof(changes[0]); ++i) {
    if (strcmp(argv[1], changes[i].label)) continue;
    const int* numbers = changes[i].numbers;
    edits[0] = upb_MiniTable_FindFieldByNumber(table, numbers[0]);
    edits[1] = upb_MiniTable_FindFieldByNumber(table, numbers[1]);
    if (!edits[0] || !edits[1]) abort();
    child_table = upb_MiniTable_SubMessage(edits[1]);
    for (int j = 2; j < 4 && numbers[j]; ++j) {
      edits[j] = upb_MiniTable_FindFieldByNumber(child_table, numbers[j]);
      if (!edits[j]) abort();
    }
  }
  static const int gm1[][3] = {{2}, {3}, {6}, {16}, {29}, {60}, {67}, {100}, {130},
                               {5}, {15, 1}, {0}};
  static const int gm2[][3] = {{3}, {4}, {30}, {21}, {71}, {109}, {210}, {211}, {212},
                               {127}, {128}, {130}, {10, 11}, {10, 31, 11}, {0}};
  static const int request[][3] = {{2}, {4}, {5}, {9}, {10}, {3, 2}, {6, 1},
                                   {7, 1}, {8, 1}, {11, 1}, {0}};
  static const int response[][3] = {{1, 2}, {2}, {3}, {4}, {6}, {0}};
  all = !strcmp(argv[1], "gm2") ? gm2 : !strcmp(argv[1], "request") ? request
      : !strcmp(argv[1], "response") ? response : gm1;
  resolve();
  wire_len = read_file(argv[3], wire, sizeof wire);
  const upb_Message* msg = parse(owner);
  for (int i = 0; i < 2; ++i) {
    const upb_Message* value = i ? upb_Message_DeepClone(msg, table, owner) : msg;
    if (!value) abort();
    upb_StringView out = encode(value, owner);
    if (out.size != wire_len) abort();
    // ORCA maps are unordered. Match the Rust driver's round-trip check.
    if (!strcmp(argv[1], "request")) {
      upb_Message* copy = upb_Message_New(table, owner);
      if (upb_Decode(out.data, out.size, copy, table, NULL,
                     kUpb_DecodeOption_CheckRequired, owner) != kUpb_DecodeStatus_Ok ||
          !upb_Message_IsEqual(msg, copy, table, 0)) abort();
    } else if (wire_len && memcmp(out.data, wire, wire_len)) {
      abort();
    }
  }
}

int main(int argc, char** argv) {
  if (argc < 5 || argc > 7) return 2;
  const int records = argc == 5;
  int op = PARSE;
  const char* name = argv[records ? 2 : 1];
  // C upb materializes its tree at parse time. The paired controls for
  // immutable and mutable access perform the same operation here.
  if (records) {
    if (!strcmp(name, "parse_tree")) name = "parse";
    if (!strcmp(name, "clone_tree")) name = "clone";
    if (!strcmp(name, "encode_tree")) name = "encode";
    if (!strcmp(name, "parse_view")) name = "parse_eq";
    if (!strcmp(name, "clone_view")) name = "clone_eq";
  }
  while (op <= EDIT_ALL && strcmp(names[op], name)) ++op;
  if (op > EDIT_ALL || (!records && op >= EDIT) || (records && op >= SCAN && op <= PARSE_EDIT) ||
      (argc == 7) != (op == PARSE_EDIT)) return 2;
  size_t n = strtoull(argv[4], NULL, 10);
  upb_Arena* owner = upb_Arena_New();
  upb_DefPool* pool = NULL;
  if (records) {
    pool = upb_DefPool_New();
    init_records(argv, pool, owner);
  } else {
    init_batch(argv, owner);
    if (op == PARSE_EDIT) {
      char expected[sizeof wire];
      size_t len = read_file(argv[6], expected, sizeof expected);
      upb_Message* check = parse(owner);
      clear_first(check);
      upb_StringView out = encode(check, owner);
      if (out.size != len || memcmp(out.data, expected, len)) abort();
    }
  }
  source = parse(owner);
  for (int i = 0; i < 16; ++i) batch(op, n);
#ifdef COUNT
  calls = requested = 0;
  batch(op, n);
  printf("%" PRIu64 " %" PRIu64 "\n", calls, requested);
#else
  uint64_t samples[256];
  uint64_t start = now(CLOCK_PROCESS_CPUTIME_ID);
  for (int i = 0; i < 256; ++i) {
    uint64_t wall = now(CLOCK_MONOTONIC);
    batch(op, n);
    samples[i] = now(CLOCK_MONOTONIC) - wall;
  }
  uint64_t cpu = now(CLOCK_PROCESS_CPUTIME_ID) - start;
  qsort(samples, 256, sizeof(uint64_t), order);
  printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", cpu, samples[127], samples[253]);
#endif
  upb_Arena_Free(owner);
  if (pool) upb_DefPool_Free(pool);
  return 0;
}
