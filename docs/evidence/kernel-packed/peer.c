#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

/* Accept a canonical Batch, decode via C upb, check byte-for-byte encoding. */
static size_t read_file(const char* path, char* dst, size_t cap) {
  FILE* f = fopen(path, "rb");
  if (!f) abort();
  size_t len = fread(dst, 1, cap, f);
  if (len == cap || ferror(f) || fclose(f)) abort();
  return len;
}

int main(int argc, char** argv) {
  if (argc != 3) return 2;
  char desc[256], wire[32768];
  size_t desc_size = read_file(argv[1], desc, sizeof(desc));
  size_t wire_size = read_file(argv[2], wire, sizeof(wire));
  upb_Arena* owner = upb_Arena_New();
  const upb_MiniTable* table = upb_MiniTable_Build(desc, desc_size, owner, NULL);
  if (!table) return 3;
  upb_Message* value = upb_Message_New(table, owner);
  if (upb_Decode(wire, wire_size, value, table, NULL,
                 kUpb_DecodeOption_CheckRequired, owner) != kUpb_DecodeStatus_Ok) return 4;
  upb_Arena* out = upb_Arena_New();
  char* encoded;
  size_t len;
  if (upb_Encode(value, table, 0, out, &encoded, &len) != kUpb_EncodeStatus_Ok) return 5;
  if (len != wire_size || (len && memcmp(wire, encoded, len))) return 6;
  upb_Arena_Free(out);
  upb_Arena_Free(owner);
  return 0;
}
