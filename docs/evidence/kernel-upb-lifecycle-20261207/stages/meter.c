#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include "upb/upb.h"
static upb_alloc_func* saved;
static uint64_t req, bytes, frees;
static void* count_c(upb_alloc* a, void* p, size_t old, size_t n, size_t* actual) {
  if(n) { ++req; bytes += n; } else if(p) ++frees;
  return saved(a,p,old,n,actual);
}
void start_meter(void) { if(saved) abort(); req=bytes=frees=0; saved=upb_alloc_global.func; upb_alloc_global.func=count_c; }
void finish_meter(uint64_t* out) { upb_alloc_global.func=saved; saved=NULL; out[0]=req;out[1]=bytes;out[2]=frees; }
