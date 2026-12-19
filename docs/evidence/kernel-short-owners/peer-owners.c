// Reuse the same pinned FASTTABLE parser, descriptor loader, encoder,
// optimization barriers and clocks as the ordinary Google kernel comparisons.
#define main original_kernel_main
#include "peer.c"
#undef main

static const upb_Message* edits;
static size_t stride;

static void edit(upb_Message* msg, upb_Arena* arena) {
  if (!stride) return;
  for (int f = 0; f < 2; ++f) {
    const upb_Array* incoming = upb_Message_GetArray(edits, fields[f]);
    if (!incoming) continue;
    upb_Array* dest = upb_Message_GetMutableArray(msg, fields[f]);
    if (!dest || upb_Array_Size(dest) != upb_Array_Size(incoming)) abort();
    for (size_t i = 0; i < upb_Array_Size(incoming); i += stride) {
      upb_StringView src = upb_Array_Get(incoming, i).str_val;
      // DeepClone copies repeated payloads even at length zero.
      // Keep a valid source address for that zero-byte memcpy.
      char* bytes = "";
      if (src.size) {
        bytes = upb_Arena_Malloc(arena, src.size);
        if (!bytes) abort();
        memcpy(bytes, src.data, src.size);
      }
      upb_Array_Set(dest, i, (upb_MessageValue){.str_val = {bytes, src.size}});
    }
  }
}

static upb_Message* copy(const upb_Message* msg, upb_Arena* arena) {
  upb_Message* out = upb_Message_DeepClone(msg, table, arena);
  if (!out) abort();
  return out;
}

#ifdef TRACE
#include <malloc.h>
typedef struct {
  size_t calls, requested, live, usable, peak, peak_usable;
} Stats;

static Stats stats;

// upb 35.1's global allocator uses free/realloc. Its arena frees each
// block with its size. Keep the actual allocator and ownership unchanged.
static void* record(upb_alloc* alloc, void* ptr, size_t old, size_t size,
                    size_t* actual) {
  (void)alloc;
  if (ptr) {
    size_t usable = malloc_usable_size(ptr);
    if (!old || old > stats.live || usable > stats.usable) abort();
    stats.live -= old;
    stats.usable -= usable;
  }
  void* next = upb_alloc_global.func(&upb_alloc_global, ptr, old, size, actual);
  if (size) {
    if (!next) abort();
    stats.calls++;
    stats.requested += size;
    stats.live += size;
    stats.usable += malloc_usable_size(next);
    if (stats.live > stats.peak) stats.peak = stats.live;
    if (stats.usable > stats.peak_usable) stats.peak_usable = stats.usable;
  }
  return next;
}

static void trace(void) {
  Stats rows[8];
  upb_alloc alloc = {record};
  upb_Arena* a = upb_Arena_Init(NULL, 0, &alloc);
  upb_Message* msg = parse(a);
  rows[0] = stats;
  edit(msg, a);
  rows[1] = stats;
  upb_Arena* b = upb_Arena_Init(NULL, 0, &alloc);
  upb_Message* first = copy(msg, b);
  rows[2] = stats;
  upb_Arena_Free(a);
  rows[3] = stats;
  upb_Arena* c = upb_Arena_Init(NULL, 0, &alloc);
  upb_Message* second = copy(first, c);
  rows[4] = stats;
  upb_Arena_Free(b);
  rows[5] = stats;
  upb_Message_Clear(second, table);
  rows[6] = stats;
  upb_Arena_Free(c);
  rows[7] = stats;
  if (stats.live || stats.usable) abort();
  for (int i = 0; i < 8; ++i) {
    Stats s = rows[i];
    printf("%zu %zu %zu %zu %zu %zu\n", s.calls, s.requested, s.live, s.usable,
           s.peak, s.peak_usable);
  }
}
#else
static void operations(enum operation op, size_t n) {
  for (size_t i = 0; i < n; ++i) {
    upb_Arena* arena = upb_Arena_New();
    upb_Message* msg;
    if (op == CLONE) {
      observe(source);
      msg = copy(source, arena);
    } else {
      msg = parse(arena);
      if (op == PARSE_EDIT) edit(msg, arena);
    }
    observe(msg);
    upb_Arena_Free(arena);
  }
}

static void measure(enum operation op, size_t n) {
  uint64_t samples[256];
  for (int i = 0; i < 16; ++i) operations(op, n);
  uint64_t start = now(CLOCK_PROCESS_CPUTIME_ID);
  for (int i = 0; i < 256; ++i) {
    uint64_t wall = now(CLOCK_MONOTONIC);
    operations(op, n);
    samples[i] = now(CLOCK_MONOTONIC) - wall;
  }
  uint64_t cpu = now(CLOCK_PROCESS_CPUTIME_ID) - start;
  qsort(samples, 256, sizeof(uint64_t), order);
  printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", cpu, samples[127], samples[253]);
}
#endif

static void check(const upb_Message* msg, const char* data, size_t size,
                  upb_Arena* arena) {
  upb_StringView encoded = encode(msg, arena);
  if (encoded.size != size || (size && memcmp(encoded.data, data, size))) abort();
}

int main(int argc, char** argv) {
  if (argc != 7) return 2;
  upb_Arena* owner = upb_Arena_New();
  char desc[128], expected[sizeof wire], edited[sizeof wire];
  size_t desc_len = read_file("table", desc, sizeof desc);
  table = upb_MiniTable_Build(desc, desc_len, owner, NULL);
  if (!table) abort();
  for (int i = 0; i < 3; ++i) {
    fields[i] = upb_MiniTable_FindFieldByNumber(table, i + 1);
    if (!fields[i]) abort();
  }
  wire_len = read_file(argv[2], wire, sizeof wire);
  size_t original_len = read_file(argv[3], expected, sizeof expected);
  size_t edited_len = read_file(argv[4], edited, sizeof edited);
  stride = strtoull(argv[5], NULL, 10);
  if (stride > sizeof wire) abort();
  upb_Message* donor = upb_Message_New(table, owner);
  if (upb_Decode(edited, edited_len, donor, table, NULL,
                 kUpb_DecodeOption_CheckRequired, owner) != kUpb_DecodeStatus_Ok)
    abort();
  edits = donor;
  upb_Message* msg = parse(owner);
  check(msg, expected, original_len, owner);
  edit(msg, owner);
  check(msg, edited, edited_len, owner);
  upb_Message* first = copy(msg, owner);
  check(first, edited, edited_len, owner);
  check(copy(first, owner), edited, edited_len, owner);
#ifdef TRACE
  trace();
#else
  upb_Message* fresh_msg = parse(owner);
  edit(fresh_msg, owner);
  source = fresh_msg;
  enum operation op = CLONE;
  if (!strcmp(argv[1], "parse")) op = PARSE;
  else if (!strcmp(argv[1], "edit")) op = PARSE_EDIT;
  else if (!strcmp(argv[1], "reclone")) source = copy(source, owner);
  else if (strcmp(argv[1], "clone") && strcmp(argv[1], "check")) abort();
  if (strcmp(argv[1], "check")) measure(op, strtoull(argv[6], NULL, 10));
#endif
  upb_Arena_Free(owner);
  return 0;
}
