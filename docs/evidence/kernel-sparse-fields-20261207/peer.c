#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "upb/upb.h"

int main(int argc, char** argv) {
  if (argc != 3) return 2;
  upb_Arena* meta = upb_Arena_New();
  const upb_MiniTable* tables[2];
  for (int i = 0; i < 2; ++i) {
    tables[i] = upb_MiniTable_Build(argv[1+i], strlen(argv[1+i]), meta, NULL);
    if (!tables[i]) abort();
  }
  char line[2048];
  while (fgets(line, sizeof(line), stdin)) {
    const char* schema = strtok(line, " \n");
    const upb_MiniTable* table = tables[strcmp(schema, "Sparse") != 0];
    const char* hex = strtok(NULL, " \n");
    const size_t len = strcmp(hex, "-") ? strlen(hex) / 2 : 0;
    char input[512];
    if (len > sizeof(input)) abort();
    for (size_t i = 0; i < len; ++i) {
      unsigned byte;
      if (sscanf(hex + 2 * i, "%2x", &byte) != 1) abort();
      input[i] = (char)byte;
    }
    upb_Arena* arena = upb_Arena_New();
    upb_Message* message = upb_Message_New(table, arena);
    if (upb_Decode(input, len, message, table, NULL, kUpb_DecodeOption_CheckRequired, arena) != kUpb_DecodeStatus_Ok) abort();
    for (char* pair; (pair = strtok(NULL, " \n")) != NULL; ) {
      uint32_t number;
      int32_t value;
      if (sscanf(pair, "%"SCNu32"=%"SCNd32, &number, &value) != 2) abort();
      const upb_MiniTableField* field = upb_MiniTable_FindFieldByNumber(table, number);
      if (!field) abort();
      if (!upb_Message_SetInt32(message, field, value, arena)) abort();
    }
    for (size_t i = 0; i < upb_MiniTable_FieldCount(table); ++i) {
      const upb_MiniTableField* f = upb_MiniTable_GetFieldByIndex(table, i);
      if (upb_Message_HasBaseField(message, f)) {
        printf("%"PRIu32"=%"PRId32",", upb_MiniTableField_Number(f), upb_Message_GetInt32(message, f, 0));
      }
    }
    char* encoded;
    size_t count;
    if (upb_Encode(message, table, 0, arena, &encoded, &count) != kUpb_EncodeStatus_Ok) abort();
    putchar(' ');
    for (size_t i=0;i<count;++i) printf("%02x", (unsigned char)encoded[i]);
    putchar('\n');
    upb_Arena_Free(arena);
  }
  upb_Arena_Free(meta);
}
