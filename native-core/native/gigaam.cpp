#include <onnxruntime_cxx_api.h>
#include <algorithm>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

static thread_local std::string g_last_error;

struct Gigaam {
    Ort::Env env{ORT_LOGGING_LEVEL_WARNING, "jarvis-gigaam"};
    Ort::SessionOptions options;
    std::unique_ptr<Ort::Session> pre, model;
    std::vector<std::string> vocab;

    explicit Gigaam(const std::string& dir) {
        options.SetIntraOpNumThreads(4);
        options.SetInterOpNumThreads(1);
        options.SetGraphOptimizationLevel(GraphOptimizationLevel::ORT_ENABLE_ALL);
        options.AddConfigEntry("session.intra_op.allow_spinning", "0");
        pre = std::make_unique<Ort::Session>(env, (dir + "/pre.onnx").c_str(), options);
        model = std::make_unique<Ort::Session>(env, (dir + "/v4_ctc.int8.onnx").c_str(), options);
        std::ifstream file(dir + "/v4_ctc_e2e_vocab.txt");
        std::string token;
        size_t id;
        while (file >> token >> id) {
            if (id > 10000) throw std::runtime_error("invalid vocabulary id");
            if (vocab.size() <= id) vocab.resize(id + 1);
            vocab[id] = token == "▁" ? " " : token;
        }
        if (vocab.empty() || vocab.back() != "<blk>") throw std::runtime_error("invalid vocabulary");
    }

    std::string recognize(const int16_t* pcm, size_t count) {
        std::vector<float> audio(count);
        std::transform(pcm, pcm + count, audio.begin(), [](int16_t x) { return x / 32768.0f; });
        auto memory = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
        int64_t wave_shape[] = {1, static_cast<int64_t>(count)};
        int64_t length = wave_shape[1];
        const int64_t length_shape[] = {1};
        Ort::Value wave[] = {
            Ort::Value::CreateTensor<float>(memory, audio.data(), audio.size(), wave_shape, 2),
            Ort::Value::CreateTensor<int64_t>(memory, &length, 1, length_shape, 1),
        };
        const char* audio_names[] = {"waveforms", "waveforms_lens"};
        const char* feature_names[] = {"features", "features_lens"};
        auto features = pre->Run(Ort::RunOptions{nullptr}, audio_names, wave, 2, feature_names, 2);
        const char* inputs[] = {"features", "feature_lengths"};
        const char* outputs[] = {"e2e_log_probs", "encoded_lengths"};
        auto result = model->Run(Ort::RunOptions{nullptr}, inputs, features.data(), 2, outputs, 2);
        auto shape = result[0].GetTensorTypeAndShapeInfo().GetShape();
        int64_t frames = result[1].GetTensorData<int64_t>()[0];
        int64_t classes = shape.at(2);
        if (frames < 0 || frames > shape.at(1) || classes != static_cast<int64_t>(vocab.size()))
            throw std::runtime_error("invalid output shape");
        const auto* values = result[0].GetTensorData<float>();
        std::string text;
        int64_t previous = -1;
        for (int64_t f = 0; f < frames; ++f) {
            const auto* row = values + f * classes;
            int64_t token = std::max_element(row, row + classes) - row;
            if (token != previous && token != classes - 1) text += vocab[token];
            previous = token;
        }
        return text;
    }
};

extern "C" __attribute__((visibility("default"))) const char* jarvis_gigaam_last_error() noexcept {
    return g_last_error.c_str();
}
extern "C" __attribute__((visibility("default"))) void* jarvis_gigaam_open(const char* dir) noexcept {
    try {
        g_last_error.clear();
        return new Gigaam(dir);
    } catch (const std::exception& e) {
        g_last_error = e.what();
        return nullptr;
    } catch (...) {
        g_last_error = "unknown native exception";
        return nullptr;
    }
}
extern "C" __attribute__((visibility("default"))) void jarvis_gigaam_close(void* ptr) noexcept {
    delete static_cast<Gigaam*>(ptr);
}
extern "C" __attribute__((visibility("default"))) int jarvis_gigaam_recognize(
    void* ptr, const int16_t* pcm, size_t count, char* output, size_t capacity) noexcept {
    try {
        if (!ptr || !pcm || count < 1600 || count > 16 * 16000 || !output || capacity == 0) return -1;
        auto text = static_cast<Gigaam*>(ptr)->recognize(pcm, count);
        if (text.size() >= capacity) return -1;
        std::memcpy(output, text.c_str(), text.size() + 1);
        return static_cast<int>(text.size());
    } catch (...) { return -1; }
}
