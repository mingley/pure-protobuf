#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "upb/upb.h"

static upb_alloc_func* original;
static uint64_t allocations, requested, frees;
static void* count(upb_alloc* a, void* p, size_t old, size_t n, size_t* actual) {
  if (n) { ++allocations; requested += n; }
  else if (p) ++frees;
  return original(a, p, old, n, actual);
}
static uint64_t cpu(void) {
  struct timespec t;
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t)) abort();
  return (uint64_t)t.tv_sec * 1000000000 + (uint64_t)t.tv_nsec;
}
static uint64_t digest(upb_Message* m, const upb_MiniTableField* const f[6]) {
  double lat = upb_Message_GetDouble(m, f[5], 0);
  uint64_t bits;
  memcpy(&bits, &lat, sizeof(bits));
  return (uint64_t)upb_Message_GetInt64(m, f[0], 0) ^
         ((uint64_t)upb_Message_GetUInt32(m, f[1], 0) << 8) ^
         ((uint64_t)upb_Message_GetBool(m, f[2], false) << 16) ^
         ((uint64_t)upb_Message_GetInt32(m, f[3], 0) << 24) ^
         (uint64_t)upb_Message_GetInt64(m, f[4], 0) ^ bits;
}
static uint64_t run(const upb_MiniTable* table, const upb_MiniTableField* const f[6],
                    const char* wire, uint64_t n, uint64_t batch) {
  uint64_t sum = 0;
  for (uint64_t i = 0; i < n; i += batch) {
    upb_Arena* arena = upb_Arena_New();
    upb_Message* msg = upb_Message_New(table, arena);
    for (uint64_t j = 0; j < batch; ++j) {
      if (j) upb_Message_Clear(msg, table);
      __asm__ __volatile__("" : : "r"(wire) : "memory");
      if (upb_Decode(wire, 23, msg, table, NULL, kUpb_DecodeOption_CheckRequired,
                     arena) != kUpb_DecodeStatus_Ok) abort();
      sum += digest(msg, f);
    }
    upb_Arena_Free(arena);
  }
  if (sum != UINT64_C(4609434220296860167) * n) abort();
  return sum;
}
int main(int argc, char** argv) {
  if (argc != 5) return 2;
  int meter = !strcmp(argv[1], "meter");
  if (!meter && strcmp(argv[1], "cpu")) return 2;
  uint64_t n = strtoull(argv[2], NULL, 10), batch = strtoull(argv[3], NULL, 10);
  if (!batch || !n || n % batch) return 2;
  char wire[23];
  FILE* input = fopen(argv[4], "rb");
  if (!input || fread(wire, 1, sizeof(wire), input) != sizeof(wire) || fgetc(input) != EOF) return 2;
  fclose(input);
  static const char desc[] = "$+P)P/P.P+P P";
  upb_Arena* owner = upb_Arena_New();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, sizeof(desc)-1, owner, NULL);
  const upb_MiniTableField* fields[6];
  if (!table) abort();
  for (int i = 0; i < 6; ++i) {
    fields[i] = upb_MiniTable_FindFieldByNumber(table, i+1);
    if (!fields[i]) abort();
  }
  // Check an incomplete fixed64 fails after a previously successful decode.
  upb_Arena* a = upb_Arena_New();
  upb_Message* m = upb_Message_New(table, a);
  if (upb_Decode(wire,23,m,table,NULL,kUpb_DecodeOption_CheckRequired,a) != kUpb_DecodeStatus_Ok) abort();
  upb_Message_Clear(m,table);
  if (upb_Decode("\x31\x05",2,m,table,NULL,kUpb_DecodeOption_CheckRequired,a) == kUpb_DecodeStatus_Ok) abort();
  upb_Arena_Free(a);
  run(table,fields,wire,(batch > 4096 ? batch : (4096/batch)*batch),batch);
  if (meter) {
    original = upb_alloc_global.func;
    upb_alloc_global.func = count;
    uint64_t sum = run(table,fields,wire,n,batch);
    upb_alloc_global.func = original;
    printf("%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%" PRIu64 "\n",allocations,requested,frees,sum);
  } else {
    uint64_t start = cpu();
    uint64_t sum = run(table,fields,wire,n,batch);
    printf("%" PRIu64 ",%" PRIu64 "\n",cpu()-start,sum);
  }
  upb_Arena_Free(owner);
}
