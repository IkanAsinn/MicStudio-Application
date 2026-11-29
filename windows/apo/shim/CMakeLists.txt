# Build DLL APO Mic Studio. BELUM DIUJI DI WINDOWS.
# Prasyarat: `cargo build -p micstudio-apo --release` (menghasilkan
# target/release/micstudio_apo.lib), Visual Studio 2022, Windows SDK.
cmake_minimum_required(VERSION 3.20)
project(MicStudioApo CXX)

set(CMAKE_CXX_STANDARD 17)
set(RUST_PROFILE "release" CACHE STRING "Profil cargo (release/debug)")
set(RUST_LIB "${CMAKE_SOURCE_DIR}/../../../target/${RUST_PROFILE}/micstudio_apo.lib")

add_library(MicStudioApo SHARED MicStudioApo.cpp dllmain.cpp MicStudioApo.def)
target_compile_definitions(MicStudioApo PRIVATE UNICODE _UNICODE)
target_compile_options(MicStudioApo PRIVATE /W4 /permissive- /guard:cf /Qspectre /sdl)
target_link_options(MicStudioApo PRIVATE /guard:cf /DYNAMICBASE /NXCOMPAT /CETCOMPAT)
# Pustaka basis APO dari Windows SDK. Nama pustaka belum pasti (TODO(windows)),
# jadi dicari dengan beberapa nama; CI mencetak daftar pustaka audio di SDK.
find_library(MSAPO_MEDIATYPE_LIB NAMES audiomediatypecrt audiomediatype)
find_library(MSAPO_BASEAPO_LIB NAMES audiobaseprocessingobject baseaudioprocessingobject)
message(STATUS "audiomediatype: ${MSAPO_MEDIATYPE_LIB}")
message(STATUS "base APO: ${MSAPO_BASEAPO_LIB}")
set(MSAPO_SDK_LIBS "")
foreach(lib IN ITEMS ${MSAPO_MEDIATYPE_LIB} ${MSAPO_BASEAPO_LIB})
  if(lib)
    list(APPEND MSAPO_SDK_LIBS "${lib}")
  endif()
endforeach()
# Pustaka sistem yang biasa dibutuhkan staticlib Rust: ws2_32 userenv ntdll bcrypt.
target_link_libraries(MicStudioApo PRIVATE "${RUST_LIB}" ${MSAPO_SDK_LIBS} ole32 uuid
                      ws2_32 userenv ntdll bcrypt advapi32)
