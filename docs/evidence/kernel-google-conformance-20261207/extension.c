// Decode exact Edition 2023 MiniTables with and without registered extensions.
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include "upb/upb.h"
#include "conformance/test_protos/test_messages_edition2023.upb_minitable.h"

int main(void) {
  upb_Arena* metadata = upb_Arena_New();
  upb_ExtensionRegistry* registered = upb_ExtensionRegistry_New(metadata);
  if (!registered ||
      upb_ExtensionRegistry_Add(registered, protobuf_test_messages_editions_extension_string_ext)
          != kUpb_ExtensionRegistryStatus_Ok ||
      upb_ExtensionRegistry_Add(registered, protobuf_test_messages_editions_extension_bytes_ext)
          != kUpb_ExtensionRegistryStatus_Ok) return 1;
  const upb_MiniTable* table = &protobuf_0test_0messages__editions__TestAllTypesEdition2023_msg_init;
  char hex[65];
  while (scanf("%64s", hex) == 1) {
    size_t n = strlen(hex)/2;
    if (n*2 != strlen(hex)) return 1;
    char data[32];
    for (size_t i=0; i<n; i++) {
      unsigned int x;
      if (sscanf(hex+2*i,"%2x",&x)!=1) return 1;
      data[i]=(char)x;
    }
    for (int use_registry=0; use_registry<=1; use_registry++) {
      upb_Arena* arena=upb_Arena_New();
      upb_Message* msg=upb_Message_New(table,arena);
      upb_DecodeStatus status=upb_Decode(data,n,msg,table,use_registry?registered:NULL,
                                          kUpb_DecodeOption_CheckRequired,arena);
      if (status != kUpb_DecodeStatus_Ok && status != kUpb_DecodeStatus_BadUtf8) return 1;
      if (use_registry) putchar(' ');
      fputs(status == kUpb_DecodeStatus_Ok ? "OK" : "BAD_UTF8", stdout);
      upb_Arena_Free(arena);
    }
    putchar('\n');
  }
  upb_Arena_Free(metadata);
}
