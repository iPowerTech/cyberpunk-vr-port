// amdnr_core.dll driven as the port drives it (neural_render.rs through the helper nvngx.dll_dlssnr.dll), on any GPU: the
// blocks' vtable slots, the feature's life, and a few evaluates whose output must come back as a picture (on a GPU the
// runtime has no network for: the input, unchanged).
//   core_test.exe <nvngx.dll_dlssnr.dll> <amdnr_core.dll> [frames]
#include <d3d12.h>
#include <dxgi1_4.h>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#define CHECK(x) do { if (!(x)) { std::printf("FAILED line %d: %s\n", __LINE__, #x); std::fflush(stdout); return 1; } } while (0)
#define OK(h) CHECK(SUCCEEDED(h))

struct Block {   // neural_render.rs Params: the slots by their offset
    void* p;
    void* slot(size_t offset) const { return *reinterpret_cast<void**>(*reinterpret_cast<char**>(p) + offset); }
    void ptr(const char* n, void* v) const { reinterpret_cast<void (*)(void*, const char*, void*)>(slot(0x00))(p, n, v); }
    void uint(const char* n, unsigned v) const { reinterpret_cast<void (*)(void*, const char*, unsigned)>(slot(0x18))(p, n, v); }
    void real(const char* n, float v) const { reinterpret_cast<void (*)(void*, const char*, float)>(slot(0x30))(p, n, v); }
    unsigned get_real(const char* n, uint64_t* v) const {
        return reinterpret_cast<unsigned (*)(void*, const char*, uint64_t*)>(slot(0x70))(p, n, v);
    }
};

static ID3D12Resource* texture(ID3D12Device* dev, unsigned w, unsigned h, DXGI_FORMAT f, D3D12_RESOURCE_STATES s, bool uav) {
    D3D12_HEAP_PROPERTIES hp{}; hp.Type = D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC d{}; d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D; d.Width = w; d.Height = h; d.DepthOrArraySize = 1;
    d.MipLevels = 1; d.Format = f; d.SampleDesc.Count = 1;
    d.Flags = uav ? D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS : D3D12_RESOURCE_FLAG_NONE;
    ID3D12Resource* r = nullptr;
    dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &d, s, nullptr, IID_PPV_ARGS(&r));
    return r;
}
static ID3D12Resource* buffer(ID3D12Device* dev, uint64_t bytes, D3D12_HEAP_TYPE t, D3D12_RESOURCE_STATES s) {
    D3D12_HEAP_PROPERTIES hp{}; hp.Type = t;
    D3D12_RESOURCE_DESC d{}; d.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER; d.Width = bytes; d.Height = 1; d.DepthOrArraySize = 1;
    d.MipLevels = 1; d.SampleDesc.Count = 1; d.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    ID3D12Resource* r = nullptr;
    dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &d, s, nullptr, IID_PPV_ARGS(&r));
    return r;
}
static void barrier(ID3D12GraphicsCommandList* l, ID3D12Resource* r, D3D12_RESOURCE_STATES a, D3D12_RESOURCE_STATES b) {
    D3D12_RESOURCE_BARRIER t{}; t.Transition.pResource = r; t.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    t.Transition.StateBefore = a; t.Transition.StateAfter = b;
    l->ResourceBarrier(1, &t);
}

int wmain(int argc, wchar_t** argv) {
    CHECK(argc >= 3);
    const int frames = argc > 3 ? _wtoi(argv[3]) : 8;
    HMODULE helper = LoadLibraryW(argv[1]);
    CHECK(helper);
    auto entry = [&](const char* n) { return reinterpret_cast<void*>(GetProcAddress(helper, n)); };
    auto load = reinterpret_cast<int (*)(const wchar_t*)>(entry("cvr_nr_load"));
    auto init = reinterpret_cast<int (*)(void*, void*, const wchar_t*, uint64_t)>(entry("cvr_nr_init"));
    auto create = reinterpret_cast<int (*)(void*, void*, void**)>(entry("cvr_nr_create"));
    auto evaluate = reinterpret_cast<int (*)(void*, void*, void*)>(entry("cvr_nr_evaluate"));
    auto release = reinterpret_cast<int (*)(void*)>(entry("cvr_nr_release"));
    auto shutdown = reinterpret_cast<int (*)(void*)>(entry("cvr_nr_shutdown"));
    CHECK(load && init && create && evaluate && release && shutdown);
    CHECK(load(argv[2]) == 1);
    HMODULE core = GetModuleHandleW(argv[2]);
    CHECK(core);
    auto capability = reinterpret_cast<int (*)(void**)>(reinterpret_cast<void*>(GetProcAddress(core, "NVSDK_NGX_D3D12_GetCapabilityParameters")));
    auto destroy = reinterpret_cast<int (*)(void*)>(reinterpret_cast<void*>(GetProcAddress(core, "NVSDK_NGX_D3D12_DestroyParameters")));
    CHECK(capability && destroy);

    ID3D12Device* dev = nullptr;
    OK(D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_12_0, IID_PPV_ARGS(&dev)));
    D3D12_COMMAND_QUEUE_DESC qd{};
    ID3D12CommandQueue* queue = nullptr;
    OK(dev->CreateCommandQueue(&qd, IID_PPV_ARGS(&queue)));
    ID3D12CommandAllocator* alloc = nullptr;
    OK(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&alloc)));
    ID3D12GraphicsCommandList* list = nullptr;
    OK(dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, nullptr, IID_PPV_ARGS(&list)));
    ID3D12Fence* fence = nullptr;
    OK(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)));
    uint64_t value = 0;
    auto submit = [&]() -> HRESULT {
        if (HRESULT h = list->Close(); FAILED(h)) return h;
        ID3D12CommandList* l = list;
        queue->ExecuteCommandLists(1, &l);
        queue->Signal(fence, ++value);
        while (fence->GetCompletedValue() < value) Sleep(1);
        if (HRESULT h = dev->GetDeviceRemovedReason(); FAILED(h)) return h;
        if (HRESULT h = alloc->Reset(); FAILED(h)) return h;
        return list->Reset(alloc, nullptr);
    };

    const wchar_t* data = L".";
    for (const DXGI_FORMAT format : {DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT}) {
        const unsigned w = 640, h = 720, bytes = format == DXGI_FORMAT_R8G8B8A8_UNORM ? 4 : 8;
        Block block{};
        CHECK(capability(&block.p) == 1 && block.p);
        block.real("DLSSNR.CvrFloatProbe", 0.375f);
        uint64_t bits = 0;
        block.get_real("DLSSNR.CvrFloatProbe", &bits);
        float back; std::memcpy(&back, &bits, 4);
        CHECK(back == 0.375f);
        if (format == DXGI_FORMAT_R8G8B8A8_UNORM) CHECK(init(dev, block.p, data, 0x0E658703ull) == 1);
        for (const char* n : {"Width", "OutWidth", "DLSSNR.Width", "DLSSNR.InputWidth", "DLSSNR.OutputWidth"}) block.uint(n, w);
        for (const char* n : {"Height", "OutHeight", "DLSSNR.Height", "DLSSNR.InputHeight", "DLSSNR.OutputHeight"}) block.uint(n, h);
        block.uint("DLSSNR.Enabled", 1);
        void* feature = nullptr;
        const int made = create(list, block.p, &feature);
        std::printf("format %d: create 0x%08X handle %p\n", int(format), unsigned(made), feature);
        CHECK(made == 1 && feature);

        const auto read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        const auto uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        ID3D12Resource* color = texture(dev, w, h, format, D3D12_RESOURCE_STATE_COPY_DEST, true);
        ID3D12Resource* output = texture(dev, w, h, format, uav, true);
        ID3D12Resource* motion = texture(dev, w, h, DXGI_FORMAT_R16G16_FLOAT, read, false);
        ID3D12Resource* depth = texture(dev, w, h, DXGI_FORMAT_R32_FLOAT, read, false);
        const unsigned pitch = (w * bytes + 255u) & ~255u;
        ID3D12Resource* up = buffer(dev, uint64_t(pitch) * h, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        ID3D12Resource* down = buffer(dev, uint64_t(pitch) * h, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        CHECK(color && output && motion && depth && up && down);
        uint8_t* m = nullptr;
        OK(up->Map(0, nullptr, reinterpret_cast<void**>(&m)));
        for (unsigned y = 0; y < h; ++y)
            for (unsigned x = 0; x < w; ++x) {
                if (bytes == 4) { const uint8_t px[4] = {uint8_t(x), uint8_t(y), uint8_t(x ^ y), 255}; std::memcpy(m + y * pitch + x * 4, px, 4); }
                else { const uint16_t px[4] = {uint16_t(0x3000 + (x & 1023)), uint16_t(0x3000 + (y & 1023)), 0x3800, 0x3C00}; std::memcpy(m + y * pitch + x * 8, px, 8); }
            }
        D3D12_TEXTURE_COPY_LOCATION tex{}, foot{};
        tex.pResource = color; tex.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        foot.pResource = up; foot.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
        foot.PlacedFootprint.Footprint = {format, w, h, 1, pitch};
        list->CopyTextureRegion(&tex, 0, 0, 0, &foot, nullptr);
        barrier(list, color, D3D12_RESOURCE_STATE_COPY_DEST, read);

        block.ptr("DLSSNR.Color", color); block.ptr("DLSSNR.Output", output);
        block.ptr("DLSSNR.MVec", motion); block.ptr("DLSSNR.Depth", depth);
        for (const char* n : {"DLSSNR.ColorSubrect", "DLSSNR.OutputSubrect", "DLSSNR.DepthSubrect", "DLSSNR.MVecSubrect"}) {
            const std::string s = n;
            block.uint((s + "BaseX").c_str(), 0); block.uint((s + "BaseY").c_str(), 0);
            block.uint((s + "Width").c_str(), w); block.uint((s + "Height").c_str(), h);
        }
        block.real("DLSSNR.MVecScaleX", float(w)); block.real("DLSSNR.MVecScaleY", float(h));
        block.uint("DLSSNR.DepthInverted", 1);
        block.real("DLSSNR.Intensity", 1.0f);
        for (int i = 0; i < frames; ++i) {
            block.uint("DLSSNR.Reset", i == 0);
            const int r = evaluate(list, feature, block.p);
            if (i < 2 || i == frames - 1) std::printf("format %d: evaluate %d -> 0x%08X\n", int(format), i, unsigned(r));
            CHECK(r == 1);
            OK(submit());
        }
        barrier(list, output, uav, D3D12_RESOURCE_STATE_COPY_SOURCE);
        tex.pResource = output; foot.pResource = down;
        list->CopyTextureRegion(&foot, 0, 0, 0, &tex, nullptr);
        OK(submit());
        uint8_t* b = nullptr;
        OK(down->Map(0, nullptr, reinterpret_cast<void**>(&b)));
        size_t different = 0, lit = 0;
        for (unsigned y = 0; y < h; ++y)
            for (unsigned x = 0; x < w * bytes; ++x) { different += b[y * pitch + x] != m[y * pitch + x]; lit += b[y * pitch + x] != 0; }
        std::printf("format %d: output %zu of %u bytes differ from the input, %zu not zero\n", int(format), different, w * h * bytes, lit);
        CHECK(lit > size_t(w) * h);
        CHECK(release(feature) == 1);
        CHECK(destroy(block.p) == 1);
    }
    std::printf("shutdown 0x%08X\nOK\n", unsigned(shutdown(dev)));
    std::fflush(stdout);
    return 0;
}
