// Minimal C++20 client for the Rust image inference ABI. Build the Android
// agent with --features infer. fish-rgb and fish-nnapi read NHWC RGB bytes.
// Other inputs and all outputs contain planar f32.
#include "../petit_agent.h"
#include <cstdio>
#include <memory>
#include <string_view>
#include <cstdlib>

int main(int argc, char** argv) {
    if (argc != 5) {
        std::fprintf(stderr, "usage: image_session fish|fish-rgb|fish-nnapi|coast|nnapi MODEL INPUT OUTPUT\n");
        return 2;
    }
    const std::string_view mode = argv[1];
    const bool rgb = mode == "fish-nnapi" || mode == "fish-rgb";
    const bool fish = rgb || mode == "fish";
    if (!fish && mode != "coast" && mode != "nnapi") return 2;
    const auto kind = mode == "fish-nnapi" ? PETIT_MODEL_FISH_NNAPI : fish ? PETIT_MODEL_FISH :
        mode == "coast" ? PETIT_MODEL_COAST : PETIT_MODEL_COAST_NNAPI_FP16;
    const uint32_t inputs = fish ? 3 * 384 * 640 : 3 * 192 * 320;
    const uint32_t outputs = fish ? 6 * 5040 : inputs;

    using File = std::unique_ptr<std::FILE, decltype(&std::fclose)>;
    File model(std::fopen(argv[2], "rb"), std::fclose);
    File frames(std::fopen(argv[3], "rb"), std::fclose);
    if (!model || !frames || std::fseek(model.get(), 0, SEEK_END)) return 3;
    const auto length = std::ftell(model.get());
    if (length <= 0 || length > UINT32_MAX) return 3;
    std::rewind(model.get());
    const auto len = static_cast<uint32_t>(length);
    std::unique_ptr<uint8_t, decltype(&std::free)> bytes(
        static_cast<uint8_t*>(std::malloc(len)), std::free);
    if (!bytes || std::fread(bytes.get(), 1, len, model.get()) != len) return 3;

    using Model = std::unique_ptr<petit_model, decltype(&maapetit_model_free_v1)>;
    Model session(maapetit_model_new_v1(bytes.get(), len, kind, 3, 0),
                  maapetit_model_free_v1);
    bytes.reset();
    if (!session) return 4;
    File result(std::fopen(argv[4], "wb"), std::fclose);
    if (!result) return 3;
    for (;;) {
        void* input = rgb ? static_cast<void*>(maapetit_model_rgb_v1(session.get(), inputs))
                          : static_cast<void*>(maapetit_model_input_v1(session.get(), inputs));
        if (!input) return 4;
        const auto size = rgb ? inputs : inputs * sizeof(float);
        const auto read = std::fread(input, 1, size, frames.get());
        if (!read && std::feof(frames.get())) return std::fflush(result.get()) ? 3 : 0;
        if (read != size) return 3;
        const float* output = maapetit_model_run_v1(session.get(), outputs);
        if (!output) return 4;
        // Decode or copy before the next session call.
        if (std::fwrite(output, sizeof(float), outputs, result.get()) != outputs) return 3;
    }
}
