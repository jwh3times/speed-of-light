// Throwaway #224. Link Intel's provider selection into the service only.
// Keep provider flags aligned with the two reader configurations in Owned.cs.
#include "PresentMonTraceConsumer.hpp"
#include "PresentMonTraceSession.hpp"

extern "C" __declspec(dllexport)
ULONG Configure224(TRACEHANDLE handle, const GUID* session, int display)
{
    try {
        // The DLL configures providers without running the console's clock setup.
        static LARGE_INTEGER start{};
        LARGE_INTEGER frequency{};
        if (!QueryPerformanceFrequency(&frequency) || frequency.QuadPart <= 0 ||
            !QueryPerformanceCounter(&start)) return ERROR_INVALID_DATA;
        InitializeTimestampInfo(&start, frequency);
        auto options = std::make_unique<PMTraceConsumer>(8192);
        options->mTrackDisplay = display != 0;
        options->mTrackFrameType = display == 1; // 2 = display intervals without frame classification.
        // Both guest images are build 26100 with event ID filtering.
        return EnableProvidersListing(handle, session, options.get(), true, true);
    } catch (...) {
        return ERROR_INVALID_DATA;
    }
}
