// Inspect two string fields with invalid wire bytes under a generated table.
#include <stdio.h>
#include <string.h>

#include "upb/upb.h"

int main(void) {
  char descriptor[100];
  while (fgets(descriptor, sizeof(descriptor), stdin)) {
    descriptor[strcspn(descriptor, "\r\n")] = 0;
    upb_Arena* arena = upb_Arena_New();
    upb_Status status;
    upb_Status_Clear(&status);
    upb_MiniTable* table =
        upb_MiniTable_Build(descriptor, strlen(descriptor), arena, &status);
    if (!table) {
      printf("INVALID %s\n", upb_Status_ErrorMessage(&status));
    } else {
      printf("VALID");
      for (int field = 1; field <= 2; ++field) {
        char wire[] = {(char)(8 * field + 2), 1, (char)0xff};
        upb_Message* message = upb_Message_New(table, arena);
        upb_DecodeStatus decoded =
            upb_Decode(wire, sizeof(wire), message, table, NULL, 0, arena);
        if (decoded == kUpb_DecodeStatus_Ok) printf(" NONE");
        else if (decoded == kUpb_DecodeStatus_BadUtf8) printf(" VERIFY");
        else {
          fprintf(stderr, "%s field %d: unexpected decode status %d\n",
                  descriptor, field, (int)decoded);
          return 1;
        }
      }
      putchar('\n');
    }
    upb_Arena_Free(arena);
  }
  return 0;
}
