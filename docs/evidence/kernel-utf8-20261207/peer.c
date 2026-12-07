// Parse the same protoc 35.1 MiniTables and wire fixtures with the public C API.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "upb/upb.h"

static upb_MiniTable* build(upb_Arena* arena, const char* descriptor) {
  upb_MiniTable* table =
      upb_MiniTable_Build(descriptor, strlen(descriptor), arena, NULL);
  if (!table) abort();
  return table;
}

int main(void) {
  upb_Arena* metadata = upb_Arena_New();
  upb_MiniTable* mixed = build(metadata, "$1T1ETEGG0");
  upb_MiniTable* uniform = build(metadata, "$1TETGG0");
  upb_MiniTable* all_text = build(metadata, "$M1E");
  const upb_MiniTable* verified_pair = build(metadata, "%1T1T");
  const upb_MiniTable* mixed_entries[] = {verified_pair, build(metadata, "%11")};
  const upb_MiniTable* uniform_entries[] = {verified_pair, build(metadata, "%1T0")};
  if (!upb_MiniTable_Link(mixed, mixed_entries, 2, NULL, 0) ||
      !upb_MiniTable_Link(uniform, uniform_entries, 2, NULL, 0)) abort();

  char name[32];
  char hex[65];
  while (scanf("%31s %64s", name, hex) == 2) {
    upb_MiniTable* table;
    if (!strcmp(name, "Mixed")) table = mixed;
    else if (!strcmp(name, "Uniform")) table = uniform;
    else if (!strcmp(name, "AllText")) table = all_text;
    else abort();

    char wire[32];
    size_t size = strlen(hex) / 2;
    if (strlen(hex) != 2 * size) abort();
    for (size_t i = 0; i < size; ++i) {
      unsigned int byte;
      if (sscanf(hex + 2 * i, "%2x", &byte) != 1) abort();
      wire[i] = (char)byte;
    }
    upb_Arena* arena = upb_Arena_New();
    upb_Message* message = upb_Message_New(table, arena);
    upb_DecodeStatus status = upb_Decode(
        wire, size, message, table, NULL, kUpb_DecodeOption_CheckRequired, arena);
    if (status == kUpb_DecodeStatus_Ok) puts("OK");
    else if (status == kUpb_DecodeStatus_BadUtf8) puts("ERR");
    else {
      fprintf(stderr, "%s %s: unexpected C decode status %d\n", name, hex, (int)status);
      return 1;
    }
    upb_Arena_Free(arena);
  }
  upb_Arena_Free(metadata);
  return 0;
}
