#define _GNU_SOURCE
#include <fcntl.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);

static _Atomic uint64_t *counts;

__attribute__((constructor)) static void init(void) {
    const char *file=getenv("RPC_WINDOW_ALLOCS");
    if (!file) return;
    int fd=open(file,O_RDWR);
    if (fd<0) _exit(124);
    counts=mmap(NULL,16,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
    if (counts==MAP_FAILED) _exit(124);
    close(fd);
}
static void observe(void *ptr, size_t bytes) {
    if (counts && ptr) {
        atomic_fetch_add_explicit(counts,1,memory_order_relaxed);
        atomic_fetch_add_explicit(counts+1,bytes,memory_order_relaxed);
    }
}
void *malloc(size_t size) { void *p=__libc_malloc(size); observe(p,size); return p; }
void *calloc(size_t n,size_t size) { void *p=__libc_calloc(n,size); observe(p,n*size); return p; }
void *realloc(void *old,size_t size) { void *p=__libc_realloc(old,size); observe(p,size); return p; }
