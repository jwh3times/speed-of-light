// Manual source probe for #225. Generate the two includes from the pinned
// PresentMon revision as described in docs/research/capture-validation.md.
#include <atomic>
#include <cstdint>
#include <functional>
#include <iostream>
#include <stdexcept>
#include <unordered_map>
#include <vector>

// Keep the upstream ring's serial arithmetic. No shared memory or concurrent
// writes here. Turn either unexpected At() warning into a failed measurement.
template<class T> using ShmVector = std::vector<T>;
struct Warning {
    void pmwatch(size_t) { throw std::runtime_error("invalid serial"); }
};
#define pmlog_warn(message) Warning{}
#include <ring.inc>
#undef pmlog_warn

struct Frame {
    uint64_t tick;
    uint64_t swapChainAddress = 1;
};
struct Store {
    pmon::ipc::ShmRing<Frame> frameData{1000, {}};
    struct { uint64_t startQpc = 0; } bookkeeping;
};

// Record exactly what reaches metric calculation. One synthetic tick per ms.
namespace util {
    struct QpcConverter { uint64_t frequency, start; };
    uint64_t GetTimestampFrequencyUint64() { return 1000; }
}
struct Sink {
    explicit Sink(size_t) {}
    std::vector<uint64_t> ticks;
    void ProcessFrame(const Frame& frame, util::QpcConverter&) {
        ticks.push_back(frame.tick);
    }
};
struct FrameMetricsSource {
    Store* pStore_;
    size_t nextFrameSerial_ = 0;
    size_t perSwapChainCapacity_ = 4096;
    std::optional<util::QpcConverter> qpcConverter_;
    std::unordered_map<uint64_t, Sink> swapChains_;
    std::function<void(uint64_t)> progressCallback_; // empty for realtime
    void ProcessNewFrames_();
    void Update();
};
#include <reader.inc>

std::vector<uint64_t> trial(size_t burst, size_t pause = 0) {
    Store store;
    FrameMetricsSource fast{&store}, slow{&store};
    auto publish = [&](size_t tick) {
        store.frameData.Push(Frame{tick});
        if ((tick + 1) % 250 == 0) fast.Update();
    };
    for (size_t tick = 0; tick < 250; ++tick) publish(tick);
    slow.Update();
    for (size_t i = 0; i < burst; ++i) publish(250 + pause + i);
    fast.Update();
    slow.Update();
    const auto& reference = fast.swapChains_.at(1).ticks;
    const auto& observed = slow.swapChains_.at(1).ticks;
    std::cout << "burst=" << burst << " pause=" << pause
              << " fast=" << reference.size() << " slow=" << observed.size()
              << " boundary=" << observed.at(249) << "->" << observed.at(250)
              << " last=" << observed.back() << '\n';
    return observed;
}

int main() {
    for (size_t burst : {250, 996, 997, 1000}) trial(burst);
    const auto overrun = trial(1250);
    const auto stall = trial(996, 254);
    std::cout << "identical slow timestamps=" << std::boolalpha << (overrun == stall) << '\n';
}
