cmake_minimum_required(VERSION 3.15)
project(kernel_peer C)
include("${protobuf_SOURCE_DIR}/src/file_lists.cmake")
set(bootstrap "${protobuf_SOURCE_DIR}/upb/reflection/cmake")
set(fast "${protobuf_SOURCE_DIR}/upb/wire/decode_fast")
set(utf8 "${protobuf_SOURCE_DIR}/third_party/utf8_range")
add_library(fast STATIC ${libupb_srcs}
    "${bootstrap}/google/protobuf/descriptor.upb_minitable.c"
    "${utf8}/utf8_range.c"
    "${fast}/cardinality.c" "${fast}/dispatch.c" "${fast}/field_fixed.c"
    "${fast}/field_message.c" "${fast}/field_string.c"
    "${fast}/field_varint.c" "${fast}/function_array.c")
target_include_directories(fast PUBLIC "${protobuf_SOURCE_DIR}" "${bootstrap}" "${utf8}")
target_compile_definitions(fast PUBLIC UPB_ENABLE_FASTTABLE)

# The Google Rust crate bundles an amalgamation without the fast parser.
# Compile the same C driver against the full release as a second control.
add_executable(upb-fast peer.c)
add_executable(upb-fast-alloc peer.c)
target_compile_definitions(upb-fast-alloc PRIVATE COUNT)
target_link_libraries(upb-fast PRIVATE fast m)
target_link_libraries(upb-fast-alloc PRIVATE fast m)
