// The AMD runtime of the port's neural render (cyberpunkvrport\amdnr\amdnr_core.dll): what DLSSNR-AMD's NGX core
// (windows/src/pe/nr_ngx_core.cpp, MIT) needs to run on the game's own D3D12 device, without its menu and its keys.
// Built by build_core.sh, beside the core's own objects; core.patch calls cvr_amdnr_start from the core's DllMain.
#include "nr_d3d12_passthrough.hpp"
#include "nr_d3d12_passthrough_backend.hpp"
#include "nr_d3d12_passthrough_net.hpp"
#include "nr_dlssnr_model.hpp"
#include "nr_pe_log.hpp"
#include "nr_pe_menu.hpp"

#include <string>

// As nr_asi_main.cpp's InitializeASI does it.
void cvr_amdnr_start() {
    namespace pass = nr::pe::d3d12_passthrough;
    pass::start();
    if (pass::enabled()) {
        pass::set_net_planner(
            [](uint32_t w, uint32_t h, int model, bool small_fp8_optimized, nr::D3d12NetPlan* out, std::string* why) {
                return nr::plan_d3d12_network(nr::pe::module_folder(), w, h, small_fp8_optimized, out, why, model,
                                              pass::arch());
            },
            &nr::d3d12_net_controls, &nr::dlssnr::frame_network);
        nr::dlssnr::set_d3d12_backend(&pass::evaluate_backend);
    }
    nr::dlssnr::keep_caller_state();
}

// The runtime's state for the AMDNR page: 0 the GPU not checked yet (it is at the first evaluate), 1 the network being
// built, 2 running, 3 no network for this GPU or driver; `seconds` how long it has been building.
extern "C" __declspec(dllexport) int cvr_amdnr_status(float* seconds) {
    namespace pass = nr::pe::d3d12_passthrough;
    *seconds = 0.0f;
    const pass::Canary check = pass::canary();
    if (check == pass::Canary::kFail) return 3;
    if (check != pass::Canary::kHit) return 0;
    const pass::PassthroughNetStatus s = pass::backend_net_status();
    *seconds = s.building_seconds;
    return s.running_net >= 0 && !s.building ? 2 : 1;
}

// NR Control (its own window over the game) stays out: the port's AMDNR page is the menu.
namespace nr::pe::menu {
void install() {}
}
