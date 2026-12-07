#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "upb/upb.h"

typedef struct {
  upb_Arena* owner;
  const upb_MiniTable* table;
  const upb_MiniTableField* id;
  const upb_MiniTableField* late;
  const upb_MiniTableField* choice;
  const upb_MiniTableField* values;
} Schema;

static uint64_t cpu_ns(void) {
  struct timespec time;
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time)) abort();
  return UINT64_C(1000000000) * time.tv_sec + time.tv_nsec;
}

static uint64_t run(const Schema* schema, const char* wire, size_t size,
                    uint64_t n, int shape) {
  uint64_t total = 0;
  for (uint64_t i = 0; i < n; ++i) {
    upb_Arena* owner = upb_Arena_New();
    upb_Message* message = upb_Message_New(schema->table, owner);
    __asm__ __volatile__("" : : "r"(wire) : "memory");
    if (upb_Decode(wire, size, message, schema->table, NULL,
                   kUpb_DecodeOption_CheckRequired, owner) != kUpb_DecodeStatus_Ok) abort();
    int32_t digest = upb_Message_GetInt32(message, schema->id, 0);
    if (shape == 2) {
      const upb_Array* arr = upb_Message_GetArray(message, schema->values);
      if (!arr || upb_Array_Size(arr) != 1) abort();
      digest += upb_Message_GetInt32(message, schema->choice, 0) + upb_Array_Get(arr, 0).int32_val;
    } else if (shape == 1) {
      digest += upb_Message_GetInt32(message, schema->late, 0);
    }
    total += digest;
    upb_Arena_Free(owner);
  }
  if (total != n * (shape == 2 ? 11 : shape == 1 ? 8 : 1)) abort();
  return total;
}

int main(int argc, char** argv) {
  if (argc != 5) return 2;
  char desc[256],wire[4096];
  FILE* file=fopen(argv[1],"rb");
  if (!file) return 2;
  size_t descriptor_size=fread(desc,1,sizeof(desc),file);fclose(file);
  file=fopen(argv[2],"rb");if(!file)return 2;
  size_t size=fread(wire,1,sizeof(wire),file);fclose(file);
  if (!size || size==sizeof(wire) || !descriptor_size || descriptor_size==sizeof(desc)) abort();
  Schema s={0};
  s.owner=upb_Arena_New();s.table=upb_MiniTable_Build(desc,descriptor_size,s.owner,NULL);
  if (!s.table) abort();
  s.id=upb_MiniTable_FindFieldByNumber(s.table,1);
  s.late=upb_MiniTable_FindFieldByNumber(s.table,64);
  s.choice=upb_MiniTable_FindFieldByNumber(s.table,66);
  s.values=upb_MiniTable_FindFieldByNumber(s.table,68);
  if (!s.id||!s.late||!s.choice||!s.values) abort();
  int shape=!strcmp(argv[3],"oneof") ? 2 : (!strcmp(argv[3],"wide_unknown") || !strcmp(argv[3],"wide_id")) ? 0 : 1;
  uint64_t n=strtoull(argv[4],NULL,10);
  run(&s,wire,size,1024,shape);
  uint64_t start=cpu_ns(), total=run(&s,wire,size,n,shape);
  printf("%" PRIu64 ",%" PRIu64 ",%" PRIu64 "\n",n,cpu_ns()-start,total);
  upb_Arena_Free(s.owner);
}
