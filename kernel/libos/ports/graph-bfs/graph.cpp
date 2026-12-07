// SPDX-License-Identifier: MPL-2.0

#include <array>
#include <cerrno>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <limits>

#include <rapidjson/document.h>
#include <rapidjson/stringbuffer.h>
#include <rapidjson/writer.h>

#include "utils.hpp"

rapidjson::Document function(const rapidjson::Value &request);

uint64_t timeSinceEpochMicrosec()
{
    using Clock = std::chrono::steady_clock;
    return std::chrono::duration_cast<std::chrono::microseconds>(
        Clock::now().time_since_epoch()).count();
}

namespace {

bool parse_decimal(const char *text, uint64_t &value)
{
    if (*text < '0' || *text > '9')
        return false;
    char *end = nullptr;
    errno = 0;
    const auto parsed = std::strtoull(text, &end, 10);
    if (errno == ERANGE || *end || parsed > std::numeric_limits<uint64_t>::max())
        return false;
    value = parsed;
    return true;
}

bool write_result(uint64_t size, uint64_t seed, bool binary)
{
    rapidjson::Document request(rapidjson::kObjectType);
    auto &allocator = request.GetAllocator();
    request.AddMember("size", static_cast<int>(size), allocator);
    request.AddMember("seed", seed, allocator);
    const auto result = function(request);

    const auto start = timeSinceEpochMicrosec();
    rapidjson::StringBuffer text;
    rapidjson::Writer<rapidjson::StringBuffer> writer(text);
    if (!result.Accept(writer))
        return false;
    if (binary) {
        const auto elapsed = timeSinceEpochMicrosec() - start;
        const std::array<uint32_t, 4> header = {
            0, static_cast<uint32_t>(text.GetSize()), static_cast<uint32_t>(elapsed), 0,
        };
        if (std::fwrite(header.data(), 1, sizeof(header), stdout) != sizeof(header))
            return false;
    } else if (std::printf("SEBS-BFS %zu\n", text.GetSize()) < 0) {
        return false;
    }
    for (size_t offset = 0; offset < text.GetSize();) {
        const size_t remaining = text.GetSize() - offset;
        const size_t chunk = remaining < 1024 ? remaining : 1024;
        if (std::fwrite(text.GetString() + offset, 1, chunk, stdout) != chunk)
            return false;
        offset += chunk;
    }
    return (binary || std::putchar('\n') != EOF) && std::fflush(stdout) == 0;
}

// The x86-64 runner uses little-endian size, seed, and response fields.
int worker()
{
    for (;;) {
        std::array<uint32_t, 3> request;
        const auto count = std::fread(request.data(), 1, sizeof(request), stdin);
        if (!count && std::feof(stdin))
            return 0;
        if (count != sizeof(request) || request[0] == 0 || request[0] > 100000)
            return 1;
        const uint64_t seed = request[1] | (static_cast<uint64_t>(request[2]) << 32);
        if (!write_result(request[0], seed, true))
            return 1;
    }
}

} // namespace

int main(int argc, char **argv)
{
    if (argc == 2 && std::strcmp(argv[1], "--worker") == 0)
        return worker();
    uint64_t size, seed;
    if (argc != 3 || !parse_decimal(argv[1], size) || size == 0 || size > 100000 ||
        !parse_decimal(argv[2], seed)) {
        std::fputs("usage: graph-bfs SIZE SEED\n", stderr);
        return 2;
    }

    return write_result(size, seed, false) ? 0 : 1;
}
