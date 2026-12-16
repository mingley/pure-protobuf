/* Same read_file and CPU clock used for the prior C upb Batch writer. */
#define main verify_write
#include <peer.c>
#undef main

__attribute__((noinline)) static void record_window(const upb_MiniTable* table,
                                                    const char* data, size_t n) {
  __asm__ __volatile__("" : : "r"(data), "r"(n) : "memory");
  upb_Arena* arena = upb_Arena_New();
  upb_Message* msg = upb_Message_New(table, arena);
  if (upb_Decode(data, n, msg, table, NULL, kUpb_DecodeOption_CheckRequired,
                 arena) != kUpb_DecodeStatus_Ok) abort();
  __asm__ __volatile__("" : : "r"(msg) : "memory");
  upb_Arena_Free(arena);
}

static uint64_t wall_ns(void) {
  struct timespec t;
  if (clock_gettime(CLOCK_MONOTONIC, &t)) abort();
  return UINT64_C(1000000000) * t.tv_sec + t.tv_nsec;
}
static int order(const void* lhs, const void* rhs) {
  uint64_t a = *(const uint64_t*)lhs, b = *(const uint64_t*)rhs;
  return (a > b) - (a < b);
}

int main(int argc, char** argv) {
  if (argc < 3 || argc > 4 || verify_write(3, argv)) return 1;
  if (argc == 3) return 0;
  char desc[256], data[32768];
  size_t len = read_file(argv[1], desc, sizeof(desc));
  size_t bytes = read_file(argv[2], data, sizeof(data));
  upb_Arena* owner = upb_Arena_New();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, len, owner, NULL);
  if (!table) return 2;
  size_t n = strtoull(argv[3], NULL, 10);
  uint64_t samples[256];
  for (size_t i = 0; i < n * 16; ++i) record_window(table, data, bytes);
  uint64_t start = cpu_ns();
  for (size_t i = 0; i < 256; ++i) {
    uint64_t before = wall_ns();
    for (size_t j = 0; j < n; ++j) record_window(table, data, bytes);
    samples[i] = wall_ns() - before;
  }
  uint64_t elapsed = cpu_ns() - start;
  qsort(samples, 256, sizeof(*samples), order);
  printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", elapsed, samples[127], samples[253]);
  upb_Arena_Free(owner);
  return 0;
}
