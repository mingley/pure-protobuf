#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

/* Accept a canonical Batch, decode via C upb, check byte-for-byte encoding. */
static size_t read_file(const char* path, char* dst, size_t cap) {
  FILE* f = fopen(path, "rb");
  if (!f) abort();
  size_t len = fread(dst, 1, cap, f);
  if (len == cap || ferror(f) || fclose(f)) abort();
  return len;
}

static uint64_t cpu_ns(void) {
  struct timespec t;
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t)) abort();
  return UINT64_C(1000000000) * t.tv_sec + t.tv_nsec;
}

/* Same lifetime as a fresh Vec: drop the destination after exposing it. */
__attribute__((noinline))
static size_t write_once(const upb_Message* value, const upb_MiniTable* table) {
  __asm__ __volatile__("" : : "r"(value) : "memory");
  upb_Arena* out = upb_Arena_New();
  char* encoded;
  size_t len;
  if (upb_Encode(value, table, 0, out, &encoded, &len) != kUpb_EncodeStatus_Ok) abort();
  __asm__ __volatile__("" : : "r"(encoded), "r"(len) : "memory");
  upb_Arena_Free(out);
  return len;
}

int main(int argc, char** argv) {
  if (argc != 3 && argc != 4) return 2;
  char desc[256], wire[32768];
  size_t desc_size = read_file(argv[1], desc, sizeof(desc));
  size_t wire_size = read_file(argv[2], wire, sizeof(wire));
  upb_Arena* owner = upb_Arena_New();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, desc_size, owner, NULL);
  if (!table) return 3;
  upb_Message* value = upb_Message_New(table, owner);
  if (upb_Decode(wire, wire_size, value, table, NULL,
                 kUpb_DecodeOption_CheckRequired, owner) != kUpb_DecodeStatus_Ok) return 4;
  upb_Arena* out = upb_Arena_New();
  char* encoded;
  size_t len;
  if (upb_Encode(value, table, 0, out, &encoded, &len) != kUpb_EncodeStatus_Ok) return 5;
  if (len != wire_size || (len && memcmp(wire, encoded, len))) return 6;
  upb_Arena_Free(out);
  if (argc == 4) {
    size_t count = strtoull(argv[3], NULL, 10);
    if (write_once(value, table) != len) abort();
    if (count) {
      for (size_t i = 0; i < 8192; ++i) write_once(value, table);
      uint64_t start = cpu_ns();
      size_t digest = 0;
      for (size_t i = 0; i < count; ++i) digest += write_once(value, table);
      uint64_t elapsed = cpu_ns() - start;
      if (digest != count * len) abort();
      printf("%" PRIu64 " %zu\n", elapsed, digest);
    }
  }
  upb_Arena_Free(owner);
  return 0;
}
