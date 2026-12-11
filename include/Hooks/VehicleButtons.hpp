#pragma once
#include "Anim/VehiclePosePolicy.hpp"
#include <cstdint>
#if CVR_RUST_ROOM
#include "Rust/CvrRust.h"
#endif

namespace cvr::input {
struct VehicleButtons {
    uint16_t owned{};
    uint16_t exitHold{};   // held for CyberpunkVR_VehicleExitHoldMs, this button leaves the car (as B)
    bool confirmOnA{},autodriveOnR3{};
};
#if CVR_RUST_ROOM
// rust/crates/cvr-body/src/policy.rs; VehicleExitHold keeps its fields (Rust has its layout).
static_assert(sizeof(VehicleButtons) == 6);
inline VehicleButtons VehicleButtonPolicy(bool mounted,int state) {
    VehicleButtons out;
    cvr_vehicle_button_policy(mounted,state,&out);
    return out;
}
class VehicleExitHold {
public:
    bool Update(bool allowed,bool held,uint64_t now,uint64_t holdMs) {
        return cvr_vehicle_exit_hold_update(this,allowed,held,now,holdMs);
    }
private:
    uint64_t m_since{};
    bool m_down{};
};
static_assert(sizeof(VehicleExitHold) == 16);
#else
inline VehicleButtons VehicleButtonPolicy(bool mounted,int state) {
    // Seated, X is the game's own (the horn, Choice1), B leaves once held, R3 is the autopilot and no L3
    // reaches the game. Window combat keeps vanilla X reload and R3; B still exits only when held.
    if(cvr::anim::IsPassengerWindowCombat(state))return {0x2000,0x2000,false,false};
    return mounted ? VehicleButtons{0x2000|0x0080|0x0040,0x2000,false,true} : VehicleButtons{};
}
class VehicleExitHold {
public:
    bool Update(bool allowed,bool held,uint64_t now,uint64_t holdMs) {
        if(!allowed || !held) { m_down=false;return false; }
        if(!m_down) { m_down=true;m_since=now; }
        return now>=m_since && now-m_since>=holdMs;
    }
private:
    uint64_t m_since{};
    bool m_down{};
};
#endif
}
