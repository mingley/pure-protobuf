#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

static upb_Arena *schema;
static const upb_MiniTable *node;
static const upb_MiniTableField *number, *child;

void node_init(const char *desc, size_t size) {
    schema = upb_Arena_New();
    upb_MiniTable *t = upb_MiniTable_Build(desc, size, schema, NULL);
    if (!t || upb_MiniTable_FieldCount(t) != 2) abort();
    number = upb_MiniTable_FindFieldByNumber(t, 1);
    child = upb_MiniTable_FindFieldByNumber(t, 2);
    if (!upb_MiniTable_SetSubMessage(t, (upb_MiniTableField *)child, t)) abort();
    node = t;
}
void node_done(void) { upb_Arena_Free(schema); }

static upb_Message *from_wire(const char *data, size_t size, upb_Arena *arena) {
    upb_Message *m = upb_Message_New(node, arena);
    if (!m || upb_Decode(data, size, m, node, NULL, kUpb_DecodeOption_CheckRequired, arena) != kUpb_DecodeStatus_Ok) abort();
    return m;
}

/* Each owned child starts in a separate arena. Release its owner after the fusion
   and pointer transfer, as the generated Rust set_child consumes its argument. */
static upb_Message *from_owned(int depth, upb_Arena **last) {
    upb_Message *m = NULL;
    for (int k = depth; k > 0; --k) {
        upb_Arena *a = upb_Arena_New();
        upb_Message *parent = upb_Message_New(node, a);
        if (!parent || !upb_Message_SetInt32(parent, number, k, a)) abort();
        if (m) {
            if (!upb_Arena_Fuse(a, *last)) abort();
            upb_Message_SetMessage(parent, child, m);
            upb_Arena_Free(*last);
        }
        m = parent;
        *last = a;
    }
    return m;
}

void node_run(int owned, int depth, const char *data, size_t size, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        upb_Arena *a = NULL;
        upb_Message *m;
        if (owned) {
            m = from_owned(depth, &a);
        } else {
            a = upb_Arena_New();
            m = from_wire(data, size, a);
        }
        __asm__ __volatile__("" : : "r"(m) : "memory");
        upb_Arena_Free(a);
    }
}

void node_check(int owned, int depth, const char *wire, size_t size) {
    upb_Arena *a = NULL;
    upb_Message *m;
    if (owned) m = from_owned(depth, &a);
    else {
        a = upb_Arena_New();
        m = from_wire(wire, size, a);
    }
    const upb_Message *cursor = m;
    for (int i = 1; i <= depth; ++i) {
        if (!cursor || upb_Message_GetInt32(cursor, number, 0) != i) abort();
        cursor = upb_Message_GetMessage(cursor, child);
    }
    if (cursor) abort();
    char *out = NULL;
    size_t length = 0;
    if (upb_Encode(m, node, 0, a, &out, &length) != kUpb_EncodeStatus_Ok ||
        length != size || memcmp(out, wire, size)) abort();
    upb_Arena_Free(a);
}

void arena_only(size_t n) {
    for (size_t i = 0; i < n; i++) {
        upb_Arena *a = upb_Arena_New();
        __asm__ __volatile__("" : : "r"(a) : "memory");
        upb_Arena_Free(a);
    }
}
