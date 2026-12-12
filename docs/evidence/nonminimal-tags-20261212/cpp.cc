#include <cstdio>
#include "tags.pb.h"

int main() {
  char data[32];
  auto size = std::fread(data, 1, sizeof(data), stdin);
  if (!size || size == sizeof(data) || std::ferror(stdin)) return 2;
  tags::Record record;
  if (!record.ParseFromArray(data, static_cast<int>(size))) {
    std::puts("err");
    return 0;
  }
  if (static_cast<unsigned char>(data[0]) == 0xa8 &&
      (!record.HasExtension(tags::extra) || record.GetExtension(tags::extra) != 7))
    return 2;
  std::string bytes;
  if (!record.SerializeToString(&bytes)) return 2;
  if (bytes.empty()) std::printf("empty");
  for (unsigned char c : bytes) std::printf("%02x", c);
  std::putchar('\n');
}
