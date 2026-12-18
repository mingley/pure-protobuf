// Same input, field walk, ownership and operation boundaries as driver.rs.
#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "upb/upb.h"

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
#define fresh upb_Arena_New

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

enum operation { PARSE, CLONE, SCAN, PARSE_SCAN, CLONE_SCAN, ENCODE };
static const char* names[] = {"parse", "clone", "scan", "parse_scan",
                              "clone_scan", "encode"};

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
    if (op == ENCODE) {
      upb_StringView out = encode(source, arena);
      observe(out.data);
      observe(out.size);
    } else {
      const upb_Message* msg = (op == PARSE || op == PARSE_SCAN)
                                   ? parse(arena)
                                   : upb_Message_DeepClone(source, table, arena);
      if (!msg) abort();
      if (op == PARSE_SCAN || op == CLONE_SCAN) {
        observe(scan(msg));
      } else {
        observe(msg);
      }
    }
    upb_Arena_Free(arena);
  }
}

int main(int argc, char** argv) {
  if (argc != 6) return 2;
  int op = PARSE;
  while (op <= ENCODE && strcmp(names[op], argv[1])) ++op;
  if (op > ENCODE) return 2;
  char desc[128], expected[sizeof wire];
  size_t desc_len = read_file("table", desc, sizeof desc);
  wire_len = read_file(argv[2], wire, sizeof wire);
  size_t len = read_file(argv[3], expected, sizeof expected);
  size_t n = strtoull(argv[4], NULL, 10);
  uint64_t checksum = strtoull(argv[5], NULL, 10);
  upb_Arena* owner = upb_Arena_New();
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
  return 0;
}
