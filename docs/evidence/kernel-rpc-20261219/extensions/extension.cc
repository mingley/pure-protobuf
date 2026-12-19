// Run against the same libprotobuf and descriptor set as the conformance suite.
#include <fstream>
#include <initializer_list>
#include <iostream>
#include <memory>
#include <string>

#include "google/protobuf/descriptor.pb.h"
#include "google/protobuf/dynamic_message.h"
#include "google/protobuf/json/json.h"
#include "google/protobuf/text_format.h"

namespace proto = google::protobuf;

std::string result(bool ok, const proto::Message& message) {
  return ok ? std::to_string(message.ByteSizeLong()) : "error";
}

int probe(const char* schema, const char* type,
          std::initializer_list<const char*> names) {
  proto::FileDescriptorSet files;
  std::ifstream input(schema, std::ios::binary);
  if (!files.ParseFromIstream(&input)) return 2;

  proto::DescriptorPool pool;
  for (const auto& file : files.file()) {
    if (!pool.BuildFile(file)) return 3;
  }
  auto* host = pool.FindMessageTypeByName(type);
  if (!host) return 4;
  proto::DynamicMessageFactory factory(&pool);
  auto* prototype = factory.GetPrototype(host);

  for (const std::string name : names) {
    std::cout << type << ',' << name;
    for (bool ignore : {false, true}) {
      std::unique_ptr<proto::Message> message(prototype->New());
      proto::json::ParseOptions options;
      options.ignore_unknown_fields = ignore;
      auto status = proto::json::JsonStringToMessage(
          "{\"" + name + "\":\"ok\"}", message.get(), options);
      std::cout << ',' << result(status.ok(), *message);
    }
    std::unique_ptr<proto::Message> message(prototype->New());
    bool ok = proto::TextFormat::ParseFromString(
        name + ": 'ok'", message.get());
    std::cout << ',' << result(ok, *message) << '\n';
  }
  return 0;
}

int main(int argc, char** argv) {
  if (argc != 3) return 1;
  std::cout << "host,name,json_bytes,json_ignore_unknown_bytes,text_bytes\n";
  int status = probe(argv[1], "protobuf_test_messages.editions.TestAllTypesEdition2023", {
    "[protobuf_test_messages.editions.extension_string]",
    "[protobuf_test_messages.proto2.extension_string]",
    "[other.extension_string]",
    "[other.optional_string]",
    "[optional_string]",
    "[extension_string]",
    "[.protobuf_test_messages.editions.extension_string]",
    "protobuf_test_messages.editions.extension_string",
    "protobuf_test_messages.proto2.extension_string",
    "extension_string",
    "optional_string",
    "other.optional_string",
  });
  if (status != 0) return status;
  return probe(argv[2], "alias.Host", {
    "other[custom]", "other.dotted", "[suffix", "custom", "dotted", "suffix",
  });
}
