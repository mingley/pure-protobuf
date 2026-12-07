#define _GNU_SOURCE
#include <fcntl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
#include <unwind.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void*, size_t);
enum { DEPTH=12, N=16384 };
struct row { uint64_t bytes, ip[DEPTH]; };
struct records { _Atomic uint64_t used; _Atomic uint64_t armed; struct row rows[N]; };
static struct records *out;
static _Thread_local int tracing;
__attribute__((constructor)) static void start(void) {
    const char *path=getenv("RPC_ALLOCS"); if (!path) return;
    int fd=open(path,O_RDWR); if(fd<0)_exit(119);
    out=mmap(0,sizeof *out,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
    if(out==MAP_FAILED)_exit(120);
    close(fd);
}
struct cursor { struct row *row; unsigned depth; };
static _Unwind_Reason_Code frame(struct _Unwind_Context *ctx, void *arg) {
    struct cursor *c=arg;
    if(c->depth>=DEPTH)return _URC_END_OF_STACK;
    c->row->ip[c->depth++]=_Unwind_GetIP(ctx);
    return _URC_NO_REASON;
}
static void record(void *ptr, size_t bytes) {
    if(!out || !atomic_load_explicit(&out->armed,memory_order_relaxed) || !ptr || tracing)return;
    tracing=1;
    uint64_t i=atomic_fetch_add_explicit(&out->used,1,memory_order_relaxed);
    if(i<N) {
        struct row *r=&out->rows[i]; r->bytes=bytes;
        struct cursor c={r,0}; _Unwind_Backtrace(frame,&c);
    }
    tracing=0;
}
void *malloc(size_t n) { void *v=__libc_malloc(n); record(v,n); return v; }
void *calloc(size_t n,size_t s){void *v=__libc_calloc(n,s); record(v,n*s); return v;}
void *realloc(void *p,size_t n){void *v=__libc_realloc(p,n); record(v,n); return v;}
