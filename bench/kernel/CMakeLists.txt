cmake_minimum_required(VERSION 3.15)
project(kernel_peer C)
# Each release lists its sources. The fast parser is not in that list.
include("${protobuf_SOURCE_DIR}/src/file_lists.cmake")
set(bootstrap "${protobuf_SOURCE_DIR}/upb/reflection/cmake")
file(GLOB fast "${bootstrap}/google/protobuf/*.upb_minitable.c"
    "${protobuf_SOURCE_DIR}/upb/wire/decode_fast/*.c")
set(sources ${libupb_srcs} ${fast})
list(REMOVE_DUPLICATES sources)
set(utf8 "${protobuf_SOURCE_DIR}/third_party/utf8_range")
add_library(fast OBJECT ${sources}
    "${utf8}/utf8_range.c")
target_include_directories(fast PUBLIC "${protobuf_SOURCE_DIR}" "${bootstrap}" "${utf8}")
target_compile_definitions(fast PUBLIC UPB_ENABLE_FASTTABLE)

# The Google Rust crate bundles an amalgamation without the fast parser.
# Compile the same C driver against the full release as a second control.
set(name upb-fast CACHE STRING "Name of the driver")
add_executable(${name} peer.c)
add_executable(${name}-alloc peer.c)
target_compile_definitions(${name}-alloc PRIVATE COUNT)
target_link_libraries(${name} PRIVATE fast m)
target_link_libraries(${name}-alloc PRIVATE fast m)
