// SPDX-License-Identifier: MPL-2.0

#include <array>
#include <cerrno>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <stdexcept>
#include <vector>

#include "function.hpp"

namespace {

constexpr size_t max_input_bytes = 32 * 1024 * 1024;
constexpr int max_dimension = 4096;
constexpr size_t max_output_bytes = 16 * 1024 * 1024;

int parse_dimension(const char *text)
{
    char *end = nullptr;
    errno = 0;
    const long value = std::strtol(text, &end, 10);
    if (errno || end == text || *end || value <= 0 || value > max_dimension)
        return 0;
    return static_cast<int>(value);
}

bool read_jpeg(std::vector<char> &jpeg)
{
    std::array<char, 16384> buffer;
    while (const size_t count = std::fread(buffer.data(), 1, buffer.size(), stdin)) {
        if (count > max_input_bytes - jpeg.size())
            return false;
        jpeg.insert(jpeg.end(), buffer.data(), buffer.data() + count);
    }
    return !std::ferror(stdin) && !jpeg.empty();
}

bool write_jpeg(const std::vector<unsigned char> &jpeg, bool hex_output)
{
    if (!hex_output)
        return std::fwrite(jpeg.data(), 1, jpeg.size(), stdout) == jpeg.size();

    if (std::printf("SEBS-JPEG %zu\n", jpeg.size()) < 0)
        return false;
    constexpr char digits[] = "0123456789abcdef";
    for (const auto byte : jpeg) {
        if (std::putchar(digits[byte >> 4]) == EOF || std::putchar(digits[byte & 15]) == EOF)
            return false;
    }
    return std::putchar('\n') != EOF;
}

struct Result {
    std::vector<unsigned char> jpeg;
    uint32_t status = 0;
    uint32_t compute_us = 0;
    uint32_t encode_us = 0;
};

using Clock = std::chrono::steady_clock;

uint32_t elapsed_us(Clock::time_point start)
{
    const auto elapsed = std::chrono::duration_cast<std::chrono::microseconds>(Clock::now() - start);
    return static_cast<uint32_t>(elapsed.count());
}

Result thumbnail(const std::vector<char> &jpeg, int width, int height)
{
    Result result;
    cv::Mat image;
    try {
        const auto start = Clock::now();
        thumbnailer_fast(jpeg, width, height, image);
        result.compute_us = elapsed_us(start);
    } catch (const std::exception &) {
        result.status = 1;
        return result;
    }
    try {
        const auto start = Clock::now();
        if (!cv::imencode(".jpg", image, result.jpeg) || result.jpeg.size() > max_output_bytes)
            result.status = 2;
        result.encode_us = elapsed_us(start);
    } catch (const std::exception &) {
        result.status = 2;
    }
    if (result.status != 0)
        result.jpeg.clear();
    return result;
}

// The native runner and the static x86-64 ELF use little-endian frame fields.
int worker()
{
    while (true) {
        std::array<uint32_t, 3> request;
        const size_t size = std::fread(request.data(), 1, sizeof(request), stdin);
        if (size == 0 && std::feof(stdin))
            return 0;
        if (size != sizeof(request))
            return 1;
        const auto length = request[0];
        const auto width = request[1];
        const auto height = request[2];
        if (length == 0 || length > max_input_bytes || width == 0 || width > max_dimension ||
            height == 0 || height > max_dimension)
            return 1;
        std::vector<char> jpeg(length);
        if (std::fread(jpeg.data(), 1, length, stdin) != length)
            return 1;
        const auto result = thumbnail(jpeg, width, height);
        const std::array<uint32_t, 4> response = {
            result.status, static_cast<uint32_t>(result.jpeg.size()), result.compute_us,
            result.encode_us,
        };
        if (std::fwrite(response.data(), 1, sizeof(response), stdout) != sizeof(response) ||
            std::fwrite(result.jpeg.data(), 1, result.jpeg.size(), stdout) != result.jpeg.size() ||
            std::fflush(stdout) != 0)
            return 1;
    }
}

} // namespace

int main(int argc, char **argv)
{
    if (argc == 2 && std::strcmp(argv[1], "--worker") == 0)
        return worker();
    const bool hex_output = argc == 4 && std::strcmp(argv[3], "--hex") == 0;
    if (argc != 3 && !hex_output) {
        std::fputs("usage: thumbnail WIDTH HEIGHT [--hex] < input.jpg\n", stderr);
        return 2;
    }
    const int width = parse_dimension(argv[1]);
    const int height = parse_dimension(argv[2]);
    if (width == 0 || height == 0)
        return 2;

    try {
        std::vector<char> jpeg;
        if (!read_jpeg(jpeg)) {
            std::fputs("invalid JPEG input\n", stderr);
            return 1;
        }
        const auto result = thumbnail(jpeg, width, height);
        if (result.status != 0) {
            std::fputs("cannot generate thumbnail\n", stderr);
            return 1;
        }
        if (!write_jpeg(result.jpeg, hex_output) || std::fflush(stdout) != 0)
            return 1;
    } catch (const std::exception &error) {
        std::fprintf(stderr, "thumbnail: %s\n", error.what());
        return 1;
    }
    return 0;
}
