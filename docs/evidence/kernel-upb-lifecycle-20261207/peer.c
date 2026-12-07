#define _POSIX_C_SOURCE 200809L
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "upb/upb.h"

static upb_Arena* descriptor_arena;
static const upb_MiniTable* table;

uint64_t process_ns(void) {
    struct timespec time;
    if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time)) abort();
    return (uint64_t)time.tv_sec * 1000000000 + time.tv_nsec;
}
void initialize_c(const char* descriptor, size_t n) {
    descriptor_arena = upb_Arena_New();
    table = upb_MiniTable_Build(descriptor, n, descriptor_arena, NULL);
    if (!table || upb_MiniTable_FieldCount(table) != 6) abort();
}
void finish_c(void) { upb_Arena_Free(descriptor_arena); }

static upb_Message* decode(const char* data, size_t len, upb_Arena* arena) {
    upb_Message* message = upb_Message_New(table, arena);
    if (!message) abort();
    return upb_Decode(data, len, message, table, NULL, kUpb_DecodeOption_CheckRequired, arena)
        == kUpb_DecodeStatus_Ok ? message : NULL;
}

void verify_c(const char* data, size_t len) {
    upb_Arena* arena = upb_Arena_New();
    upb_Message* message = decode(data, len, arena);
    if (!message) abort();
    #define FIELD(n) upb_MiniTable_FindFieldByNumber(table, n)
    if (upb_Message_GetInt64(message, FIELD(1), 0) != 7 ||
        upb_Message_GetUInt32(message, FIELD(2), 0) != 3 ||
        !upb_Message_GetBool(message, FIELD(3), false) ||
        upb_Message_GetInt32(message, FIELD(4), 0) != 1 ||
        upb_Message_GetInt64(message, FIELD(5), 0) != 1700000000 ||
        upb_Message_GetDouble(message, FIELD(6), 0.0) != 1.5) abort();
    char* output = NULL;
    size_t size = 0;
    if (upb_Encode(message, table, 0, arena, &output, &size) != kUpb_EncodeStatus_Ok ||
        size != len || memcmp(output, data, size)) abort();
    if (decode("\x31\x05", 2, arena)) abort();  /* truncated fixed64 control */
    upb_Arena_Free(arena);
}

void run_c(const char* data, size_t len, size_t iterations) {
    for (size_t i = 0; i < iterations; ++i) {
        upb_Arena* arena = upb_Arena_New();
        upb_Message* message = decode(data, len, arena);
        if (!message) abort();
        __asm__ __volatile__("" : : "r"(message) : "memory");
        upb_Arena_Free(arena);
    }
}
