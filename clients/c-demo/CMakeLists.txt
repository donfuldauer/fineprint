# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

cmake_minimum_required(VERSION 3.24)
project(fineprint_demo LANGUAGES C)
include(FetchContent)
FetchContent_Declare(yyjson
  DOWNLOAD_EXTRACT_TIMESTAMP TRUE
  URL https://codeload.github.com/ibireme/yyjson/tar.gz/refs/tags/0.12.0
  URL_HASH SHA256=b16246f617b2a136c78d73e5e2647c6f1de1313e46678062985bdcf1f40bb75d)
FetchContent_MakeAvailable(yyjson)

set(FP_LIB_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../target/release" CACHE PATH "Rust cdylib directory")
add_executable(fp-demo main.c)
target_compile_features(fp-demo PRIVATE c_std_11)
target_include_directories(fp-demo PRIVATE ../../include)
target_link_libraries(fp-demo PRIVATE yyjson)
if(MSVC)
  target_compile_options(fp-demo PRIVATE /W4 /WX)
  target_compile_definitions(fp-demo PRIVATE _CRT_SECURE_NO_WARNINGS)
  target_link_options(fp-demo PRIVATE /STACK:16777216)
  target_link_libraries(fp-demo PRIVATE "${FP_LIB_DIR}/fineprint_ffi.dll.lib")
  add_custom_command(TARGET fp-demo POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
    "${FP_LIB_DIR}/fineprint_ffi.dll" "$<TARGET_FILE_DIR:fp-demo>")
else()
  target_compile_options(fp-demo PRIVATE -Wall -Wextra -Wpedantic -Werror)
  target_link_libraries(fp-demo PRIVATE "${FP_LIB_DIR}/libfineprint_ffi${CMAKE_SHARED_LIBRARY_SUFFIX}")
endif()
