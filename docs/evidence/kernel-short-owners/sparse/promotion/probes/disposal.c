// Included after the ordinary parse, edit and verification functions.
#include <pthread.h>

enum { COUNT = 8, WARM = 16, SAMPLES = 128 };

typedef struct {
  upb_Arena* arena;
  const upb_Message* msg;
  const char* expected;
  size_t size;
} Detached;

static void* verify_detached(void* ptr) {
  Detached* d = ptr;
  upb_Arena* scratch = upb_Arena_New();
  check(d->msg, d->expected, d->size, scratch);
  upb_Arena_Free(scratch);
  upb_Arena_Free(d->arena);
  return NULL;
}

static void check_transfer(upb_Arena* donor, const char* expected, size_t len) {
  upb_Arena* arena = upb_Arena_New();
  upb_Message* msg = parse(arena);
  edit(msg, arena);
  for (int f = 0; f < 2; ++f) {
    const upb_Array* from = upb_Message_GetArray(edits, fields[f]);
    if (!from) continue;
    const upb_Array* to = upb_Message_GetArray(msg, fields[f]);
    if (!to || upb_Array_Size(to) != upb_Array_Size(from)) abort();
    for (size_t i = 0; i < upb_Array_Size(to); ++i) {
      upb_StringView a = upb_Array_Get(from, i).str_val;
      upb_StringView b = upb_Array_Get(to, i).str_val;
      if (a.size != b.size || (a.size && a.data == b.data)) abort();
    }
  }
  edits = NULL;
  upb_Arena_Free(donor);
  memset(wire, 0, wire_len);
  Detached d = {arena, msg, expected, len};
  pthread_t receiver;
  if (pthread_create(&receiver, NULL, verify_detached, &d)) abort();
  if (pthread_join(receiver, NULL)) abort();
}

typedef struct {
  pthread_barrier_t barrier;
  upb_Arena* arenas[COUNT];
  uint64_t cpu, wall;
  int stop;
} Disposal;

static void dispose_batch(Disposal* work) {
  uint64_t start = now(CLOCK_THREAD_CPUTIME_ID);
  uint64_t wall = now(CLOCK_MONOTONIC);
  for (int i = 0; i < COUNT; ++i) upb_Arena_Free(work->arenas[i]);
  work->wall = now(CLOCK_MONOTONIC) - wall;
  work->cpu = now(CLOCK_THREAD_CPUTIME_ID) - start;
}

static void rendezvous(Disposal* work) {
  int rc = pthread_barrier_wait(&work->barrier);
  if (rc && rc != PTHREAD_BARRIER_SERIAL_THREAD) abort();
}

static void* receiver(void* ptr) {
  Disposal* work = ptr;
  for (;;) {
    rendezvous(work);
    if (work->stop) return NULL;
    dispose_batch(work);
    rendezvous(work);
  }
}

static void measure_drop(int remote) {
  Disposal work = {0};
  pthread_t thread;
  if (pthread_barrier_init(&work.barrier, NULL, 2) ||
      pthread_create(&thread, NULL, receiver, &work)) abort();
  uint64_t cpu = 0, wall[SAMPLES];
  for (int i = 0; i < WARM + SAMPLES; ++i) {
    for (int j = 0; j < COUNT; ++j) {
      upb_Arena* arena = upb_Arena_New();
      upb_Message* msg = parse(arena);
      edit(msg, arena);
      observe(msg);
      work.arenas[j] = arena;
    }
    if (remote) {
      rendezvous(&work);
      rendezvous(&work);
    } else {
      dispose_batch(&work);
    }
    if (i >= WARM) {
      cpu += work.cpu;
      wall[i - WARM] = work.wall;
    }
  }
  work.stop = 1;
  rendezvous(&work);
  if (pthread_join(thread, NULL) || pthread_barrier_destroy(&work.barrier)) abort();
  qsort(wall, SAMPLES, sizeof(uint64_t), order);
  printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", cpu, wall[63], wall[126]);
}
