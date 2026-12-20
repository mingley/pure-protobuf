// Single-threaded x86-64 Linux allocator replay. No message parsing or payload access.
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

enum { LIMIT = 32768 };
static struct { unsigned id, size; } requests[LIMIT];
static void *volatile slots[LIMIT];
static unsigned count;

static uint64_t cpu_ns(void) {
  struct timespec now;
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &now)) abort();
  return (uint64_t)now.tv_sec * 1000000000 + now.tv_nsec;
}

static uint64_t measure(unsigned n, int real, int upb) {
  uint64_t start = cpu_ns();
  for (unsigned i = 0; i < n; ++i) {
    for (unsigned k = 0; k < count; ++k) {
      unsigned id = requests[k].id;
      size_t size = requests[k].size;
      void *old = slots[id];
      if (size) {
        void *next = &requests[k];
        if (real) next = (old || upb) ? realloc(old, size) : malloc(size);
        if (!next) abort();
        slots[id] = next;
      } else {
        if (!old) abort();
        if (real) free(old);
        slots[id] = NULL;
      }
    }
  }
  return cpu_ns() - start;
}

int main(void) {
  unsigned upb, rounds, order;
  if (scanf("%u%u%u%u", &upb, &rounds, &order, &count) != 4 ||
      upb > 1 || order > 1 || rounds < 1 || rounds > 16384 || count > LIMIT)
    return 2;
  unsigned char occupied[LIMIT] = {0};
  unsigned live = 0;
  uint64_t total = 0;
  for (unsigned i = 0; i < count; ++i) {
    unsigned id, size;
    if (scanf("%u%u", &id, &size) != 2 || id >= LIMIT ||
        (total += size) > 16 * 1024 * 1024) return 2;
    if (!size) {
      if (!occupied[id]) return 2;
      occupied[id] = 0;
      --live;
    } else if (!occupied[id]) {
      occupied[id] = 1;
      ++live;
    }
    requests[i].id = id;
    requests[i].size = size;
  }
  if (live) return 2;
  uint64_t ns[2];
  measure(8, 1, upb);
  measure(8, 0, upb);
  ns[order] = measure(rounds, order, upb);
  ns[1 - order] = measure(rounds, 1 - order, upb);
  printf("%llu %llu\n", (unsigned long long)ns[1], (unsigned long long)ns[0]);
  return 0;
}
