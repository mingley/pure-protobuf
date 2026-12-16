#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "upb/upb.h"

/* Match the Rust loop built without or with --cfg cycle. */
enum { WIDTH = 256, WARMUP = 8192 };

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

static size_t iterations(const char* s) {
  char* end;
  errno = 0;
  uintmax_t n = strtoumax(s, &end, 10);
  if (*s < '0' || *s > '9' || *end || errno || n > SIZE_MAX ||
      n < WIDTH || n % WIDTH != 0) exit(2);
  return (size_t)n;
}

static inline size_t slot(size_t i) {
#ifdef CYCLE
  return i & (WIDTH - 1);
#else
  (void)i;
  return 0;
#endif
}

/* As with longs_mut(), cache the field descriptor but look up the array
 * again on each fresh call. Both paths check bounds even under -DNDEBUG. */
static inline upb_Array* checked(upb_Message* msg, const upb_MiniTableField* f,
                                 size_t index) {
  upb_Array* a = upb_Message_GetMutableArray(msg, f);
  if (!a || index >= upb_Array_Size(a)) abort();
  return a;
}

__attribute__((noinline))
static void fresh(upb_Message* msg, const upb_MiniTableField* f, size_t index,
                  uint64_t value) {
  __asm__ __volatile__("" : "+r"(msg) : : "memory");
  uint64_t* data = upb_Array_MutableDataPtr(checked(msg, f, index));
  data[index] = value;
  __asm__ __volatile__("" : : "r"(msg) : "memory");
}

/* Hold the array, not its backing pointer or length. Make the same object
 * opaque before and after each edit as the Rust black_box barriers do. */
__attribute__((noinline))
static void held(upb_Array* a, size_t index, uint64_t value) {
  __asm__ __volatile__("" : "+r"(a) : : "memory");
  if (!a || index >= upb_Array_Size(a)) abort();
  uint64_t* data = upb_Array_MutableDataPtr(a);
  data[index] = value;
  __asm__ __volatile__("" : : "r"(a) : "memory");
}

__attribute__((noinline))
static void record_window(upb_Message* msg, const upb_MiniTableField* f,
                          bool keep, size_t count) {
  if (keep) {
    upb_Array* a = upb_Message_GetMutableArray(msg, f);
    for (size_t i = 0; i < count; ++i) held(a, slot(i), (uint64_t)i);
  } else {
    for (size_t i = 0; i < count; ++i) fresh(msg, f, slot(i), (uint64_t)i);
  }
}

static upb_Message* parse(const upb_MiniTable* table, upb_Arena* owner,
                          const char* bytes, size_t len) {
  upb_Message* msg = upb_Message_New(table, owner);
  if (!msg || upb_Decode(bytes, len, msg, table, NULL, kUpb_DecodeOption_CheckRequired,
                         owner) != kUpb_DecodeStatus_Ok) abort();
  return msg;
}

static void verify(const upb_Message* msg, const upb_MiniTableField* f,
                   const uint64_t expected[WIDTH]) {
  const upb_Array* a = upb_Message_GetArray(msg, f);
  if (!a || upb_Array_Size(a) != WIDTH) abort();
  for (size_t j = 0; j < WIDTH; ++j) {
    if (upb_Array_Get(a, j).uint64_val != expected[j]) abort();
  }
}

/* BINARY DESC f3-256 {fresh|held} ITERATIONS [OUTPUT] */
int main(int argc, char** argv) {
  if (argc != 5 && argc != 6) return 2;
  bool keep = !strcmp(argv[3], "held");
  if (!keep && strcmp(argv[3], "fresh")) return 2;
  size_t count = iterations(argv[4]);
  char desc[256], wire[32768];
  size_t desc_size = read_file(argv[1], desc, sizeof(desc));
  size_t wire_size = read_file(argv[2], wire, sizeof(wire));
  upb_Arena* owner = upb_Arena_New();
  if (!owner) abort();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, desc_size, owner, NULL);
  if (!table) abort();
  const upb_MiniTableField* f = upb_MiniTable_FindFieldByNumber(table, 3);
  if (!f || !upb_MiniTableField_IsArray(f) ||
      upb_MiniTableField_Type(f) != kUpb_FieldType_Fixed64) abort();
  upb_Message* msg = parse(table, owner, wire, wire_size);
  const upb_Array* original = upb_Message_GetArray(msg, f);
  if (!original || upb_Array_Size(original) != WIDTH) abort();

  /* Whole cycles overwrite all warmup edits. Fixed-index edits leave every
   * sibling untouched, so snapshot those values before even the warmup. */
  uint64_t expected[WIDTH];
  for (size_t j = 0; j < WIDTH; ++j) {
#ifdef CYCLE
    expected[j] = (uint64_t)(count - WIDTH + j);
#else
    expected[j] = j ? upb_Array_Get(original, j).uint64_val : (uint64_t)(count - 1);
#endif
  }

  record_window(msg, f, keep, WARMUP);
  uint64_t start = cpu_ns();
  record_window(msg, f, keep, count);
  uint64_t elapsed = cpu_ns() - start;

  /* Verify both the edited array and a fresh parse of its encoded bytes. */
  verify(msg, f, expected);
  char* encoded;
  size_t len;
  if (upb_Encode(msg, table, 0, owner, &encoded, &len) != kUpb_EncodeStatus_Ok ||
      len != wire_size) abort();
  verify(parse(table, owner, encoded, len), f, expected);
  if (argc == 6) {
    FILE* out = fopen(argv[5], "wb");
    if (!out || fwrite(encoded, 1, len, out) != len || fclose(out)) abort();
  }
  upb_Arena_Free(owner);
  printf("%" PRIu64 "\n", elapsed);
  return 0;
}
