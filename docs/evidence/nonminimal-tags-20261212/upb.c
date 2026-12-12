#include <stdio.h>
#include "tags.upb.h"
#include "upb/mini_table/extension_registry.h"

int main(void) {
  char data[32];
  size_t size = fread(data, 1, sizeof(data), stdin);
  if (size == 0 || size == sizeof(data) || ferror(stdin)) return 2;

  upb_Arena* arena = upb_Arena_New();
  if (!arena) return 2;
  upb_ExtensionRegistry* registry = upb_ExtensionRegistry_New(arena);
  if (!registry || upb_ExtensionRegistry_Add(registry, tags_extra_ext) !=
                       kUpb_ExtensionRegistryStatus_Ok) return 2;
  tags_Record* record = tags_Record_parse_ex(data, size, registry, 0, arena);
  if (!record) {
    puts("err");
  } else {
    if ((unsigned char)data[0] == 0xa8 &&
        (!tags_has_extra(record) || tags_extra(record) != 7)) return 2;
    size_t n = 0;
    const char* bytes = tags_Record_serialize(record, arena, &n);
    if (!bytes) return 2;
    if (n == 0) printf("empty");
    for (size_t i = 0; i < n; i++) printf("%02x", (unsigned char)bytes[i]);
    putchar('\n');
  }
  upb_Arena_Free(arena);
  return 0;
}
