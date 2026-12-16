/* Deep clone the same live source and drop each fresh destination. */
#define main verify_write
#include <peer.c>
#undef main

__attribute__((noinline)) static void record_window(const upb_MiniTable* table,
                                                    const upb_Message* source) {
  __asm__ __volatile__("" : : "r"(source) : "memory");
  upb_Arena* arena = upb_Arena_New();
  upb_Message* copy = upb_Message_DeepClone(source, table, arena);
  if (!copy) abort();
  __asm__ __volatile__("" : : "r"(copy) : "memory");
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
  char desc[256], data[32768];
  size_t len = read_file(argv[1], desc, sizeof(desc));
  size_t bytes = read_file(argv[2], data, sizeof(data));
  upb_Arena* owner = upb_Arena_New();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, len, owner, NULL);
  if (!table) return 2;
  upb_Message* source = upb_Message_New(table, owner);
  if (upb_Decode(data, bytes, source, table, NULL, kUpb_DecodeOption_CheckRequired,
                 owner) != kUpb_DecodeStatus_Ok) return 3;
  upb_Arena* out = upb_Arena_New();
  upb_Message* copy = upb_Message_DeepClone(source, table, out);
  char* wire;
  size_t wire_len;
  if (!copy || upb_Encode(copy, table, 0, out, &wire, &wire_len) != kUpb_EncodeStatus_Ok ||
      wire_len != bytes || (wire_len && memcmp(data, wire, wire_len))) return 4;
  upb_Arena_Free(out);
  if (argc == 3) {
    upb_Arena_Free(owner);
    return 0;
  }
  size_t n = strtoull(argv[3], NULL, 10);
  uint64_t samples[256];
  for (size_t i = 0; i < n * 16; ++i) record_window(table, source);
  uint64_t start = cpu_ns();
  for (size_t i = 0; i < 256; ++i) {
    uint64_t before = wall_ns();
    for (size_t j = 0; j < n; ++j) record_window(table, source);
    samples[i] = wall_ns() - before;
  }
  uint64_t elapsed = cpu_ns() - start;
  qsort(samples, 256, sizeof(*samples), order);
  printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", elapsed, samples[127], samples[253]);
  upb_Arena_Free(owner);
  return 0;
}
