// C upb on the inputs that main.rs writes with CODEC_WIRE. It mirrors the
// ownership, field walk and operation boundaries of the Rust driver.
// Usage: codec-upb CASE OPERATION ITERATIONS SAMPLES DESCRIPTORS WIRE
#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "google/protobuf/descriptor.upb.h"
#include "upb/message/accessors.h"
#include "upb/message/array.h"
#include "upb/message/copy.h"
#include "upb/message/map.h"
#include "upb/reflection/def.h"
#include "upb/wire/decode.h"
#include "upb/wire/encode.h"

#define observe(x) __asm__ __volatile__("" : : "r"(x) : "memory")
#define check(x) do { if (!(x)) { fprintf(stderr, "failed: %s\n", #x); abort(); } } while (0)

static char* load(const char* path, size_t* len) {
  FILE* f = fopen(path, "rb");
  check(f && !fseek(f, 0, SEEK_END));
  *len = ftell(f);
  rewind(f);
  char* data = malloc(*len + 1);
  check(data && fread(data, 1, *len, f) == *len && !fclose(f));
  return data;
}

static uint64_t cpu_ns(void) {
  struct timespec t;
  check(!clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t));
  return UINT64_C(1000000000) * t.tv_sec + t.tv_nsec;
}

static const upb_DefPool* pool;
static const upb_MiniTable* table;
static const char* wire;
static size_t wire_len;

static const upb_MiniTable* find(const char* name) {
  const upb_MessageDef* def = upb_DefPool_FindMessageByName(pool, name);
  check(def);
  return upb_MessageDef_MiniTable(def);
}

// Generated accessors read from constant tables. Look the fields up once so
// that only the access itself is timed.
static const upb_MiniTableField *top[10], *meta[4];
static const upb_MiniTable* rpc_fields;

static void lookup(const upb_MiniTable* t, const upb_MiniTableField** out, int n) {
  for (int i = 1; i < n; ++i) check(out[i] = upb_MiniTable_FindFieldByNumber(t, i));
}

static uint64_t bytes(upb_StringView s) {
  uint64_t sum = 0;
  for (size_t i = 0; i < s.size; ++i) sum += (unsigned char)s.data[i];
  return sum;
}
#define TEXT(m, f) bytes(upb_Message_GetString(m, f, (upb_StringView){0}))
#define I64(m, f) ((uint64_t)upb_Message_GetInt64(m, f, 0))

static uint64_t touch_strings(const upb_Message* m, const upb_MiniTableField* f) {
  const upb_Array* a = upb_Message_GetArray(m, f);
  if (!a) return 0;
  const upb_StringView* v = upb_Array_DataPtr(a);
  uint64_t sum = 0;
  for (size_t i = 0, n = upb_Array_Size(a); i < n; ++i) sum += bytes(v[i]);
  return sum;
}
static uint64_t touch_u64(const upb_Message* m, const upb_MiniTableField* f) {
  const upb_Array* a = upb_Message_GetArray(m, f);
  if (!a) return 0;
  const uint64_t* v = upb_Array_DataPtr(a);
  uint64_t sum = 0;
  for (size_t i = 0, n = upb_Array_Size(a); i < n; ++i) sum += v[i];
  return sum;
}
static uint64_t touch_u32(const upb_Message* m, const upb_MiniTableField* f) {
  const upb_Array* a = upb_Message_GetArray(m, f);
  if (!a) return 0;
  const uint32_t* v = upb_Array_DataPtr(a);
  uint64_t sum = 0;
  for (size_t i = 0, n = upb_Array_Size(a); i < n; ++i) sum += v[i];
  return sum;
}
static uint64_t touch_meta(const upb_Message* m) {
  return I64(m, meta[1]) + I64(m, meta[2]) + TEXT(m, meta[3]);
}
static uint64_t touch_rpc(const upb_Message* m) {
  uint64_t sum = I64(m, top[1]) + TEXT(m, top[2]) + TEXT(m, top[3]) + TEXT(m, top[4]);
  const upb_Message* child = upb_Message_GetMessage(m, top[5]);
  if (child) sum += 1 + touch_meta(child);
  sum += touch_u64(m, top[6]) + touch_strings(m, top[7]);
  const upb_Map* map = upb_Message_GetMap(m, top[8]);
  if (map) {
    size_t iter = kUpb_Map_Begin;
    upb_MessageValue key, value;
    while (upb_Map_Next(map, &key, &value, &iter)) sum += bytes(key.str_val) + bytes(value.str_val);
  }
  return sum + TEXT(m, top[9]);
}

enum shape { EMPTY, SCALARS, TEXT1, WORDS32, WORDS64, STRINGS, ENVELOPE, NODE, PAGE, RPC, ORDERS } shape;
static const struct { const char* prefix; const char* type; enum shape shape; int fields; } shapes[] = {
    {"empty", "cases.Empty", EMPTY, 1},
    {"scalars", "cases.Scalars", SCALARS, 7},
    {"name_", "cases.Name", TEXT1, 2},
    {"blob_", "cases.Blob", TEXT1, 2},
    {"packed_256", "cases.Ids", WORDS64, 2},
    {"packed_uint64_", "packed.Counters", WORDS64, 2},
    {"packed_uint32_", "packed.Counters32", WORDS32, 2},
    {"fixed32_", "records.Fixed32s", WORDS32, 2},
    {"fixed64_", "records.Fixed64s", WORDS64, 2},
    {"double_", "records.Doubles", WORDS64, 2},
    {"tags_", "cases.Tags", STRINGS, 2},
    {"chunks_", "records.Chunks", STRINGS, 2},
    {"envelope", "cases.Envelope", ENVELOPE, 3},
    {"nested_", "cases.Node", NODE, 3},
    {"page_", "records.Page", PAGE, 2},
    {"rpc_", "cases.Rpc", RPC, 10},
    {"orders_", "records.Orders", ORDERS, 2},
};

static uint64_t touch(const upb_Message* m) {
  uint64_t sum = 0;
  switch (shape) {
    case EMPTY: return 0;
    case SCALARS: {
      double lat = upb_Message_GetDouble(m, top[6], 0);
      memcpy(&sum, &lat, 8);
      return sum + I64(m, top[1]) + upb_Message_GetUInt32(m, top[2], 0) +
             upb_Message_GetBool(m, top[3], 0) + upb_Message_GetInt32(m, top[4], 0) + I64(m, top[5]);
    }
    case TEXT1: return TEXT(m, top[1]);
    case WORDS32: return touch_u32(m, top[1]);
    case WORDS64: return touch_u64(m, top[1]);
    case STRINGS: return touch_strings(m, top[1]);
    case ENVELOPE: return TEXT(m, top[2]) + touch_meta(upb_Message_GetMessage(m, top[1]));
    case NODE:
      for (; m; m = upb_Message_GetMessage(m, top[2])) sum += upb_Message_GetInt32(m, top[1], 0);
      return sum;
    case RPC: return touch_rpc(m);
    case PAGE:
    case ORDERS: {
      const upb_Array* a = upb_Message_GetArray(m, top[0]);
      const upb_Message* const* v = upb_Array_DataPtr(a);
      for (size_t i = 0, n = upb_Array_Size(a); i < n; ++i)
        sum += shape == PAGE ? touch_meta(v[i]) : touch_rpc(v[i]);
      return sum;
    }
  }
  abort();
}

static upb_Message* parse(upb_Arena* arena) {
  upb_Message* m = upb_Message_New(table, arena);
  check(m && upb_Decode(wire, wire_len, m, table, NULL, 0, arena) == kUpb_DecodeStatus_Ok);
  return m;
}
static upb_StringView encode(const upb_Message* m, upb_Arena* arena) {
  upb_StringView out;
  char* data;
  check(upb_Encode(m, table, 0, arena, &data, &out.size) == kUpb_EncodeStatus_Ok);
  out.data = data;
  return out;
}

int main(int argc, char** argv) {
  check(argc == 7);
  upb_Arena* owner = upb_Arena_New();
  upb_DefPool* defs = upb_DefPool_New();
  size_t size, count, index = 0;
  char* data = load(argv[5], &size);
  google_protobuf_FileDescriptorSet* set = google_protobuf_FileDescriptorSet_parse(data, size, owner);
  check(set);
  const google_protobuf_FileDescriptorProto* const* files = google_protobuf_FileDescriptorSet_file(set, &count);
  for (size_t i = 0; i < count; ++i) check(upb_DefPool_AddFile(defs, files[i], NULL));
  pool = defs;
  const size_t known = sizeof shapes / sizeof *shapes;
  while (index < known && strncmp(argv[1], shapes[index].prefix, strlen(shapes[index].prefix))) ++index;
  check(index < known);
  shape = shapes[index].shape;
  table = find(shapes[index].type);
  if (shape == ORDERS) {
    lookup(find("cases.Rpc"), top, 10);
    check(top[0] = upb_MiniTable_FindFieldByNumber(table, 1));
  } else if (shape == PAGE) {
    check(top[0] = upb_MiniTable_FindFieldByNumber(table, 1));
  } else {
    lookup(table, top, shapes[index].fields);
  }
  lookup(find("cases.Meta"), meta, 4);
  wire = load(argv[6], &wire_len);

  enum { PARSE, READ, ROUND_TRIP, BUILD } op;
  if (!strcmp(argv[2], "parse_owned")) op = PARSE;
  else if (!strcmp(argv[2], "read_all")) op = READ;
  else if (!strcmp(argv[2], "round_trip")) op = ROUND_TRIP;
  else if (!strcmp(argv[2], "build")) op = BUILD;
  else return 2;
  const upb_Message* source = parse(owner);
  upb_StringView first = encode(source, owner);
  check(first.size == wire_len);
  if (strcmp(argv[1], "rpc_mixed")) check(!memcmp(first.data, wire, wire_len));
  uint64_t n = strtoull(argv[3], NULL, 10), checksum = touch(source);
  int samples = atoi(argv[4]);
  check(n && samples > 0);
  printf("{\"backend\":\"upb\",\"checksum\":%" PRIu64 ",\"wire_bytes\":%zu,\"samples\":[", checksum, wire_len);
  for (int s = -1; s < samples; ++s) {
    uint64_t start = cpu_ns(), limit = s < 0 ? n / 10 + 1 : n;
    for (uint64_t i = 0; i < limit; ++i) {
      observe(wire);
      upb_Arena* arena = upb_Arena_New();
      // The copy stands in for generated setters, which upb needs a plugin for.
      const upb_Message* m = op == BUILD ? upb_Message_DeepClone(source, table, arena) : parse(arena);
      check(m);
      if (op == READ) {
        observe(touch(m));
      } else if (op >= ROUND_TRIP) {
        upb_StringView out = encode(m, arena);
        observe(out.data);
      }
      observe(m);
      upb_Arena_Free(arena);
    }
    if (s >= 0) printf("%s{\"cpu_ns\":%" PRIu64 ",\"iterations\":%" PRIu64 "}", s ? "," : "", cpu_ns() - start, n);
  }
  puts("]}");
  upb_DefPool_Free(defs);
  upb_Arena_Free(owner);
}
