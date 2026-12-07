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
  const upb_MiniTable* child = build(meta, "$((");
  const upb_MiniTable* required = build(meta, "$(N(");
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
  upb_MiniTable* layer = build(meta, "$33");
  const upb_MiniTable* wrappers[] = {layer, maps};
  if (!upb_MiniTable_Link(layer, wrappers, 2, NULL, 0)) abort();
  int number, key, enforce, layers;
  char encoded[4097];
  while (scanf("%d %d %d %d %4096s", &number, &key, &enforce, &layers, encoded) == 5) {
    char wire[2048];
    size_t size = strlen(encoded) / 2;
    if (2 * size != strlen(encoded) || number < 1 || number > 7) abort();
    for (size_t i = 0; i < size; ++i) {
      unsigned int byte;
      if (sscanf(encoded + 2*i, "%2x", &byte) != 1) abort();
      wire[i] = (char)byte;
    }
    upb_Arena* arena = upb_Arena_New();
    const upb_MiniTable* root = layers ? layer : maps;
    upb_Message* message = upb_Message_New(root, arena);
    int options = enforce ? kUpb_DecodeOption_CheckRequired : 0;
    if (upb_Decode(wire, size, message, root, NULL, options, arena) != kUpb_DecodeStatus_Ok) {
      puts("ERR");
    } else {
      const upb_Message* map_message = message;
      for (int i = 0; i < layers; ++i) {
        map_message = upb_Message_GetMessage(map_message, upb_MiniTable_FindFieldByNumber(layer, i + 1 == layers ? 2 : 1));
        if (!map_message) abort();
      }
      const upb_Map* map = upb_Message_GetMap(map_message, upb_MiniTable_FindFieldByNumber(maps, number));
      upb_MessageValue map_key = {.int32_val = key}, value;
      if (!map || !upb_Map_Get(map, map_key, &value)) {
        printf("absent");
      } else {
        printf("value=");
        const upb_MiniTable* sub = number == 5 ? child : required;
        printf("%d", upb_Message_GetInt32(value.msg_val, upb_MiniTable_FindFieldByNumber(sub, 1),
                                          number == 5 ? 71 : 0));
      }
      char* output = NULL;
      size_t length = 0;
      upb_EncodeStatus status = upb_Encode(message, root, 0, arena, &output, &length);
      putchar(' ');
      if (status != kUpb_EncodeStatus_Ok) printf("encode-error");
      else if (layers) printf("len=%zu", length);
      else hex(output, length);
      putchar('\n');
    }
    upb_Arena_Free(arena);
  }
  upb_Arena_Free(meta);
}
