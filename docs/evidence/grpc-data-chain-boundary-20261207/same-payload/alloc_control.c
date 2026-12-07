#include <assert.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
int main(int argc, char **argv) {
    assert(argc == 2);
    int fd = open(argv[1], O_RDONLY);
    assert(fd >= 0);
    volatile uint64_t *snapshot = mmap(0,16,PROT_READ,MAP_SHARED,fd,0);
    assert(snapshot != MAP_FAILED);
    uint64_t count = snapshot[0], bytes = snapshot[1];
    void *a = malloc(31), *b = calloc(3,7);
    assert(a && b);
    a = realloc(a,65);
    assert(a && snapshot[0]-count == 3 && snapshot[1]-bytes == 117);
    free(a); free(b);
    return 0;
}
