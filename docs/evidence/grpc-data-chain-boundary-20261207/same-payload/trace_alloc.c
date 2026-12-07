/* Linux/glibc-only diagnostic for tested malloc/calloc/realloc entry points. */
#include <fcntl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
struct counters { _Atomic uint64_t calls, bytes; };
static struct counters *totals;
__attribute__((constructor)) static void start(void) {
    const char *path = getenv("PBRS_ALLOC_FILE");
    if (!path) return;
    int fd = open(path, O_RDWR);
    if (fd < 0) _exit(119);
    totals = mmap(0, sizeof *totals, PROT_READ|PROT_WRITE, MAP_SHARED, fd, 0);
    if (totals == MAP_FAILED) _exit(120);
    close(fd);
}
static void record(void *ptr, size_t bytes) {
    if (totals && ptr) {
        atomic_fetch_add_explicit(&totals->calls, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&totals->bytes, bytes, memory_order_relaxed);
    }
}
void *malloc(size_t bytes) {
    void *ptr = __libc_malloc(bytes);
    record(ptr, bytes);
    return ptr;
}
void *calloc(size_t n, size_t size) {
    void *ptr = __libc_calloc(n, size);
    record(ptr, n*size);
    return ptr;
}
void *realloc(void *old, size_t bytes) {
    void *ptr = __libc_realloc(old, bytes);
    record(ptr, bytes);
    return ptr;
}
