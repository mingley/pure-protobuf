#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "upb/upb.h"

enum { WARMUP = 8192 };

static uint64_t cpu_ns(void) {
  struct timespec t;
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t)) abort();
  return UINT64_C(1000000000) * t.tv_sec + t.tv_nsec;
}

static size_t read_file(const char* path, char* bytes, size_t cap) {
  FILE* f = fopen(path, "rb");
  if (!f) abort();
  size_t n = fread(bytes, 1, cap, f);
  if (n == cap || ferror(f) || fclose(f)) abort();
  return n;
}

static size_t number(const char* s) {
  char* end;
  errno = 0;
  uintmax_t n = strtoumax(s, &end, 10);
  if (*s < '0' || *s > '9' || *end || errno || n > SIZE_MAX) exit(2);
  return (size_t)n;
}

static inline uint64_t sample(size_t i) {
  return (uint64_t)i ^ UINT64_C(0x9e3779b97f4a7c15);
}

/* Match a fresh longs_mut() per call. Retain the index check under -DNDEBUG. */
static inline upb_Array* checked(upb_Message* msg, const upb_MiniTableField* f, size_t index) {
  __asm__ __volatile__("" : "+r"(msg) : : "memory");
  upb_Array* a = upb_Message_GetMutableArray(msg, f);
  if (!a || index >= upb_Array_Size(a)) abort();
  return a;
}

__attribute__((noinline))
static void generic(upb_Message* msg, const upb_MiniTableField* f, size_t index, uint64_t value) {
  upb_Array_Set(checked(msg, f, index), index, (upb_MessageValue){.uint64_val = value});
  __asm__ __volatile__("" : : "r"(msg) : "memory");
}

/* The typed pointer path used by generated mutable repeated scalar accessors. */
__attribute__((noinline))
static void typed(upb_Message* msg, const upb_MiniTableField* f, size_t index, uint64_t value) {
  uint64_t* data = upb_Array_MutableDataPtr(checked(msg, f, index));
  data[index] = value;
  __asm__ __volatile__("" : : "r"(msg) : "memory");
}

static void edits(upb_Message* msg, const upb_MiniTableField* f, bool use_typed,
                  size_t count, bool cycle, size_t index, size_t mask) {
  if (use_typed) {
    for (size_t i = 0; i < count; ++i) typed(msg, f, cycle ? i & mask : index, sample(i));
  } else {
    for (size_t i = 0; i < count; ++i) generic(msg, f, cycle ? i & mask : index, sample(i));
  }
}

/* edit-c {generic|typed} DESC WIRE COUNT {cycle|INDEX} [OUTPUT] */
int main(int argc, char** argv) {
  if (argc != 6 && argc != 7) return 2;
  bool use_typed = !strcmp(argv[1], "typed");
  if (!use_typed && strcmp(argv[1], "generic")) return 2;
  size_t count = number(argv[4]);
  bool cycle = !strcmp(argv[5], "cycle");
  size_t index = cycle ? 0 : number(argv[5]);
  char desc[256], wire[32768];
  size_t desc_size = read_file(argv[2], desc, sizeof(desc));
  size_t wire_size = read_file(argv[3], wire, sizeof(wire));
  upb_Arena* owner = upb_Arena_New();
  if (!owner) abort();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, desc_size, owner, NULL);
  if (!table) abort();
  const upb_MiniTableField* f = upb_MiniTable_FindFieldByNumber(table, 3);
  if (!f || !upb_MiniTableField_IsArray(f) || upb_MiniTableField_Type(f) != kUpb_FieldType_Fixed64)
    abort();
  upb_Message* msg = upb_Message_New(table, owner);
  if (!msg || upb_Decode(wire, wire_size, msg, table, NULL, kUpb_DecodeOption_CheckRequired,
                         owner) != kUpb_DecodeStatus_Ok) abort();
  const upb_Array* a = upb_Message_GetArray(msg, f);
  size_t n = a ? upb_Array_Size(a) : 0;
  if (index >= n || (cycle && (n & (n - 1)))) return 3;
  uint64_t* before = malloc(n * sizeof(*before));
  if (!before) abort();
  for (size_t j = 0; j < n; ++j) before[j] = upb_Array_Get(a, j).uint64_val;

  edits(msg, f, use_typed, WARMUP, cycle, index, n - 1);
  uint64_t start = cpu_ns();
  edits(msg, f, use_typed, count, cycle, index, n - 1);
  uint64_t elapsed = cpu_ns() - start;

  /* A short timed pass can leave warmup writes visible. Check every slot. */
  a = upb_Message_GetArray(msg, f);
  if (!a || upb_Array_Size(a) != n) abort();
  size_t last = (count ? count : WARMUP) - 1;
  for (size_t j = 0; j < n; ++j) {
    uint64_t expected = before[j];
    if (cycle) {
      size_t end = j < count ? count : WARMUP;
      if (j < end) expected = sample(j + ((end - 1 - j) / n) * n);
    } else if (j == index) {
      expected = sample(last);
    }
    if (upb_Array_Get(a, j).uint64_val != expected) abort();
  }
  free(before);
  uint64_t result = upb_Array_Get(a, cycle ? last % n : index).uint64_val;
  char* encoded;
  size_t len;
  if (upb_Encode(msg, table, 0, owner, &encoded, &len) != kUpb_EncodeStatus_Ok || len != wire_size)
    abort();
  if (argc == 7) {
    FILE* out = fopen(argv[6], "wb");
    if (!out || fwrite(encoded, 1, len, out) != len || fclose(out)) abort();
  }
  printf("%" PRIu64 " %" PRIu64 "\n", elapsed, result);
  upb_Arena_Free(owner);
  return 0;
}
