#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

static upb_MiniTable* build(upb_Arena* arena, const char* descriptor) {
  upb_MiniTable* table = upb_MiniTable_Build(descriptor, strlen(descriptor), arena, NULL);
  if (!table) abort();
  return table;
}
static void hex(const char* data, size_t size) {
  for (size_t i = 0; i < size; ++i) printf("%02x", (unsigned char)data[i]);
}
int main(void) {
  upb_Arena* meta = upb_Arena_New();
  upb_MiniTable* maps = build(meta, "$GGGGGGG");
  const upb_MiniTable* child = build(meta, "$(");
  const upb_MiniTable* required = build(meta, "$(N");
  upb_MiniTable* child_entry = build(meta, "%(3");
  upb_MiniTable* required_entry = build(meta, "%(3");
  upb_MiniTable* enum_entry = build(meta, "%(4");
  const upb_MiniTableEnum* enumeration = upb_MiniTableEnum_Build("!$", 2, meta, NULL);
  if (!enumeration || !upb_MiniTable_Link(enum_entry, NULL, 0, &enumeration, 1)) abort();
  const upb_MiniTable* entries[] = {
    build(meta, "%(("), build(meta, "%(/"), build(meta, "%(1"),
    build(meta, "%(0"), child_entry, required_entry, enum_entry
  };
  if (!upb_MiniTable_Link(child_entry, &child, 1, NULL, 0) ||
      !upb_MiniTable_Link(required_entry, &required, 1, NULL, 0) ||
      !upb_MiniTable_Link(maps, entries, 7, NULL, 0)) abort();
  int number, key, enforce;
  char encoded[257];
  while (scanf("%d %d %d %256s", &number, &key, &enforce, encoded) == 4) {
    char wire[128];
    size_t size = strlen(encoded) / 2;
    if (2 * size != strlen(encoded) || number < 1 || number > 7) abort();
    for (size_t i = 0; i < size; ++i) {
      unsigned int byte;
      if (sscanf(encoded + 2*i, "%2x", &byte) != 1) abort();
      wire[i] = (char)byte;
    }
    upb_Arena* arena = upb_Arena_New();
    upb_Message* message = upb_Message_New(maps, arena);
    int options = enforce ? kUpb_DecodeOption_CheckRequired : 0;
    if (upb_Decode(wire, size, message, maps, NULL, options, arena) != kUpb_DecodeStatus_Ok) {
      puts("ERR");
    } else {
      const upb_Map* map = upb_Message_GetMap(message, upb_MiniTable_FindFieldByNumber(maps, number));
      upb_MessageValue map_key = {.int32_val = key}, value;
      if (!map || !upb_Map_Get(map, map_key, &value)) {
        printf("absent");
      } else {
        printf("value=");
        if (number == 1 || number == 7) printf("%d", value.int32_val);
        else if (number == 2) printf("%d", value.bool_val);
        else if (number == 3 || number == 4) hex(value.str_val.data, value.str_val.size);
        else {
          const upb_MiniTable* sub = number == 5 ? child : required;
          printf("%d", upb_Message_GetInt32(value.msg_val, upb_MiniTable_FindFieldByNumber(sub, 1),
                                            number == 5 ? 71 : 0));
        }
      }
      char* output = NULL;
      size_t length = 0;
      if (upb_Encode(message, maps, 0, arena, &output, &length) != kUpb_EncodeStatus_Ok) abort();
      putchar(' ');
      hex(output, length);
      putchar('\n');
    }
    upb_Arena_Free(arena);
  }
  upb_Arena_Free(meta);
}
