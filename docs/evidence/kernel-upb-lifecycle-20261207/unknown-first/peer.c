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
static uint64_t run(const upb_MiniTable* t, const upb_MiniTableField* const f[6],
                    const char* wire, size_t size, uint64_t n, bool forward) {
  uint64_t sum=0;
  for (uint64_t i=0; i<n; i++) {
    upb_Arena* a=upb_Arena_New();
    upb_Message* m=upb_Message_New(t,a);
    __asm__ __volatile__("" : : "r"(wire) : "memory");
    if (upb_Decode(wire,size,m,t,NULL,kUpb_DecodeOption_CheckRequired,a)!=kUpb_DecodeStatus_Ok) abort();
    uint64_t d=digest(m,f);
    if (forward) {
      char* result=NULL;size_t length=0;
      if (upb_Encode(m,t,0,a,&result,&length)!=kUpb_EncodeStatus_Ok || !length) abort();
      __asm__ __volatile__("" : : "r"(result) : "memory");
      d ^= length ^ (uint8_t)result[length-1];
    }
    sum+=d;
    upb_Arena_Free(a);
  }
  uint64_t expected=UINT64_C(4609434220296860167);
  if (forward) expected ^= size ^ (uint8_t)wire[size-1];
  if (sum != n*expected) abort();
  return sum;
}
int main(int argc,char** argv) {
  if (argc!=5) return 2;
  const char* mode=argv[1],*shape=argv[2];
  uint64_t n=strtoull(argv[3],NULL,10);
  bool forward=!strcmp(shape,"forward");
  char wire[4096];
  FILE* input=fopen(argv[4],"rb"); if(!input) return 2;
  size_t size=fread(wire,1,sizeof(wire),input);
  if(!size||size==sizeof(wire)||ferror(input))abort();
  fclose(input);
  static const char desc[]="$+P)P/P.P+P P";
  upb_Arena* schema=upb_Arena_New();
  const upb_MiniTable* t=upb_MiniTable_Build(desc,sizeof(desc)-1,schema,NULL);
  const upb_MiniTableField* f[6];
  for(int i=0;i<6;i++){f[i]=upb_MiniTable_FindFieldByNumber(t,i+1);if(!f[i])abort();}
  if(!strcmp(mode,"verify")){
    upb_Arena* a=upb_Arena_New();
    upb_Message* m=upb_Message_New(t,a);
    if(upb_Decode(wire,size,m,t,NULL,kUpb_DecodeOption_CheckRequired,a)!=kUpb_DecodeStatus_Ok)abort();
    if(digest(m,f)!=UINT64_C(4609434220296860167))abort();
    char* result=NULL;size_t length=0;
    if(upb_Encode(m,t,0,a,&result,&length)!=kUpb_EncodeStatus_Ok || length!=size || memcmp(wire,result,size))abort();
    const char* bad[]={"\xaa\x08\x02\xff","\xab\x08\xb4\x08","\xa8\x08\x80"};
    int lengths[]={4,4,3};
    for(int i=0;i<3;i++){upb_Message_Clear(m,t);if(upb_Decode(bad[i],lengths[i],m,t,NULL,kUpb_DecodeOption_CheckRequired,a)==kUpb_DecodeStatus_Ok)abort();}
    upb_Arena_Free(a);
  } else if(!strcmp(mode,"meter")){
    original=upb_alloc_global.func;upb_alloc_global.func=count;
    uint64_t sum=run(t,f,wire,size,n,forward);upb_alloc_global.func=original;
    printf("%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%" PRIu64 "\n",n,allocations,requested,frees,sum);
  } else if(!strcmp(mode,"cpu")){
    run(t,f,wire,size,1024,forward);uint64_t start=cpu();uint64_t sum=run(t,f,wire,size,n,forward);
    printf("%" PRIu64 ",%" PRIu64 ",%" PRIu64 "\n",n,cpu()-start,sum);
  } else {return 2;}
  upb_Arena_Free(schema);
}
