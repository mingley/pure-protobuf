#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "upb/upb.h"
#include "inputs.h"

enum Shape { EMPTY, SCALARS, NAME, NAME8, NODE4 };
static const char *names[] = {"empty", "scalars", "name", "name8", "node4"};
static const char *descriptors[] = {DESC_Empty, DESC_Scalars, DESC_Name, DESC_Name, DESC_Node};

static void check(int ok) {
    if (!ok) abort();
}

static upb_Arena *arena(void) {
    upb_Arena *a = upb_Arena_New();
    check(a != NULL);
    return a;
}

static upb_MiniTable *schema(enum Shape s, upb_Arena *owner) {
    const char *desc = descriptors[s];
    upb_MiniTable *t = upb_MiniTable_Build(desc, strlen(desc), owner, NULL);
    check(t != NULL);
    if (s == NODE4) {
        const upb_MiniTableField *child = upb_MiniTable_FindFieldByNumber(t, 2);
        check(child && upb_MiniTable_SetSubMessage(t, (upb_MiniTableField *)child, t));
    }
    return t;
}

static upb_Message *source(enum Shape s, const upb_MiniTable *t, upb_Arena *a) {
    upb_Message *m = upb_Message_New(t, a);
    check(m != NULL);
    if (s == NAME || s == NAME8) {
        const upb_MiniTableField *f = upb_MiniTable_FindFieldByNumber(t, 1);
        for (int c = s == NAME ? 'h' : 'a'; c <= 'h'; ++c) {
            char *buf = upb_Arena_Malloc(a, 1024);
            check(buf != NULL);
            memset(buf, c, 1024);
            check(upb_Message_SetString(m, f, upb_StringView_FromDataAndSize(buf, 1024), a));
        }
    } else if (s == SCALARS || s == NODE4) {
        const unsigned char *wire = s == SCALARS ? wire_scalars : wire_node4;
        size_t size = s == SCALARS ? sizeof wire_scalars : sizeof wire_node4;
        check(upb_Decode((const char *)wire, size, m, t, NULL, kUpb_DecodeOption_CheckRequired, a)
              == kUpb_DecodeStatus_Ok);
    }
    return m;
}

static void verify_bytes(enum Shape s, const upb_Message *m, const upb_MiniTable *t) {
    upb_Arena *a = arena();
    char *wire = NULL;
    size_t size;
    check(upb_Encode(m, t, kUpb_EncodeOption_CheckRequired, a, &wire, &size) == kUpb_EncodeStatus_Ok);
    if (s == NAME || s == NAME8) {
        check(size == 1027 && memcmp(wire, "\x0a\x80\x08", 3) == 0);
        for (size_t i = 3; i < size; ++i) check(wire[i] == 'h');
    } else if (s == SCALARS) {
        check(size == sizeof wire_scalars && memcmp(wire, wire_scalars, size) == 0);
    } else if (s == NODE4) {
        check(size == sizeof wire_node4 && memcmp(wire, wire_node4, size) == 0);
    } else {
        check(size == 0);
    }
    upb_Arena_Free(a);
}

static void verify(enum Shape s, const upb_MiniTable *t) {
    upb_Arena *a = arena(), *b = arena();
    upb_Message *m = source(s, t, a);
    upb_Message *copy = upb_Message_DeepClone(m, t, b);
    check(copy && copy != m);
    verify_bytes(s, m, t);
    const upb_MiniTableField *f = upb_MiniTable_FindFieldByNumber(t, 1);
    if (s == NAME || s == NAME8) {
        upb_StringView def = upb_StringView_FromDataAndSize("", 0);
        upb_StringView orig = upb_Message_GetString(m, f, def);
        upb_StringView clone = upb_Message_GetString(copy, f, def);
        check(orig.size == 1024 && clone.size == orig.size && clone.data != orig.data);
        // source() allocated these writable bytes from its own arena.
        memset((char *)orig.data, 'x', orig.size);
    } else if (s == NODE4) {
        const upb_MiniTableField *child = upb_MiniTable_FindFieldByNumber(t, 2);
        const upb_Message *p = copy;
        for (int depth = 1; depth <= 4; ++depth) {
            check(p && m && p != m && upb_Message_GetInt32(p, f, 0) == depth);
            if (depth == 4) {
                check(!upb_Message_GetMessage(p, child));
                check(upb_Message_SetInt32(m, f, 99, a));
            } else {
                p = upb_Message_GetMessage(p, child);
                m = upb_Message_GetMutableMessage(m, child);
            }
        }
    } else if (s == SCALARS) {
        check(upb_Message_SetInt64(m, f, 99, a));
    }
    upb_Arena_Free(a);
    verify_bytes(s, copy, t);
    upb_Arena_Free(b);
}

static void copies(const upb_Message *m, const upb_MiniTable *t, uint64_t n) {
    for (uint64_t i = 0; i < n; ++i) {
        upb_Arena *dest = arena();
        check(upb_Message_DeepClone(m, t, dest) != NULL);
        upb_Arena_Free(dest);
    }
}

#ifdef METER
void start_meter(void);
void finish_meter(uint64_t *result);
#else
static uint64_t ns(clockid_t clock) {
    struct timespec t;
    check(clock_gettime(clock, &t) == 0);
    return (uint64_t)t.tv_sec * UINT64_C(1000000000) + (uint64_t)t.tv_nsec;
}
#endif

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "verify") == 0) {
        for (enum Shape s = EMPTY; s <= NODE4; ++s) {
            upb_Arena *a = arena();
            verify(s, schema(s, a));
            upb_Arena_Free(a);
        }
        puts("verified");
        return 0;
    }
    if (argc != 3) return 2;
    enum Shape s = EMPTY;
    while (s <= NODE4 && strcmp(names[s], argv[1]) != 0) ++s;
    if (s > NODE4 || argv[2][0] < '0' || argv[2][0] > '9') return 2;
    char *end;
    errno = 0;
    uint64_t n = strtoull(argv[2], &end, 10);
    if (errno || *end || !n) return 2;
    upb_Arena *setup = arena();
    const upb_MiniTable *t = schema(s, setup);
    upb_Message *m = source(s, t, setup);
#ifdef METER
    uint64_t counts[3];
    start_meter();
    copies(m, t, n);
    finish_meter(counts);
    printf("%" PRIu64 ",%" PRIu64 ",%" PRIu64 "\n", counts[0], counts[1], counts[2]);
#else
    copies(m, t, n / 8);
    uint64_t wall = ns(CLOCK_MONOTONIC), cpu = ns(CLOCK_PROCESS_CPUTIME_ID);
    copies(m, t, n);
    uint64_t elapsed_cpu = ns(CLOCK_PROCESS_CPUTIME_ID) - cpu;
    uint64_t elapsed_wall = ns(CLOCK_MONOTONIC) - wall;
    printf("%" PRIu64 ",%" PRIu64 "\n", elapsed_cpu, elapsed_wall);
#endif
    upb_Arena_Free(setup);
    return 0;
}
