#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

static upb_MiniTable* table(const char* descriptor, upb_Arena* arena) {
  upb_MiniTable* t = upb_MiniTable_Build(descriptor, strlen(descriptor), arena, NULL);
  if (!t) abort();
  return t;
}
int main(void) {
  upb_Arena* metadata = upb_Arena_New();
  upb_MiniTable* node = table("$3G2FGG0", metadata);
  upb_MiniTable* message_entry = table("%(3", metadata);
  const upb_MiniTable* root = node;
  const upb_MiniTable* children[] = {node, node, table("$(", metadata), table("$(", metadata),
                                     message_entry, table("%((", metadata)};
  if (!upb_MiniTable_Link(message_entry, &root, 1, NULL, 0) ||
      !upb_MiniTable_Link(node, children, 6, NULL, 0)) abort();
  char mode[16], shape[64], encoded[4097];
  unsigned layers;
  while (scanf("%15s %63s %u %4096s", mode, shape, &layers, encoded) == 4) {
    char wire[2048];
    size_t size = !strcmp(encoded, "-") ? 0 : strlen(encoded) / 2;
    for (size_t i = 0; i < size; ++i) {
      unsigned byte;
      if (sscanf(encoded + 2*i, "%2x", &byte) != 1) abort();
      wire[i] = (char)byte;
    }
    upb_Arena* arena = upb_Arena_New();
    upb_Message* message = upb_Message_New(node, arena);
    upb_DecodeStatus decoded = upb_Decode(wire, size, message, node, NULL,
                                          kUpb_DecodeOption_CheckRequired, arena);
    if (decoded != kUpb_DecodeStatus_Ok) {
      if (!strcmp(mode, "build") || (decoded != kUpb_DecodeStatus_MaxDepthExceeded &&
          (strcmp(shape, "unknown_group") || decoded != kUpb_DecodeStatus_Malformed))) abort();
      puts("parse-error");
    } else {
      if (!strcmp(mode, "build")) {
        if (!strcmp(shape, "empty_map")) {
          if (!upb_Message_GetOrCreateMutableMap(message, message_entry,
                 upb_MiniTable_FindFieldByNumber(node, 5), arena)) abort();
        } else if (!strcmp(shape, "empty_repeated") || !strcmp(shape, "empty_repeated_group")) {
          int number = !strcmp(shape, "empty_repeated") ? 2 : 4;
          if (!upb_Message_GetOrCreateMutableArray(message, upb_MiniTable_FindFieldByNumber(node, number), arena)) abort();
        }
        for (unsigned i = 0; i < layers; ++i) {
          upb_Message* parent = upb_Message_New(node, arena);
          upb_Message_SetMessage(parent, upb_MiniTable_FindFieldByNumber(node, 1), message);
          message = parent;
        }
      }
      char* output = NULL;
      size_t length = 0;
      upb_EncodeStatus status = upb_Encode(message, node, 0, arena, &output, &length);
      if (status == kUpb_EncodeStatus_Ok) printf("ok %zu\n", length);
      else if (status == kUpb_EncodeStatus_MaxDepthExceeded) puts("encode-error");
      else abort();
    }
    upb_Arena_Free(arena);
  }
  upb_Arena_Free(metadata);
}
