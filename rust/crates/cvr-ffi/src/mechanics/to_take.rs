//! SOMETHING TO TAKE, told to the XInput merge each frame (cvr_rig::vrik::xinput): does the game show the choices of an
//! interaction, a dialogue or a loot window? xr_swap_x_a=2 swaps X and A only then, and in a vehicle either mode swaps
//! them only for a dialogue.
use super::boards;
use red4ext_abi::cname::CName;
use red4ext_abi::handle::Handle;
use red4ext_abi::rtti::{Class, RttiKind};

/// The number of entries in the array `list` of the struct in the board's `field`, 0 while its `flag` (when it has one) is
/// not set: a hidden hub keeps its choices.
fn entries(board: &Handle, def: &Handle, field: &str, list: &str, flag: Option<&str>) -> u32 {
    let read = |data: *mut core::ffi::c_void, class: &Class| {
        // SAFETY: the struct's own properties, checked by kind: a bool, a DynArray (entries, capacity, size).
        unsafe {
            if let Some(flag) = flag {
                if !*class.property(CName::hashed(flag))?.value_ptr::<bool>(data) {
                    return None;
                }
            }
            let array = class.property(CName::hashed(list))?;
            (array.ty.as_ref()?.kind() == RttiKind::Array as u8).then(|| *(array.value_ptr::<u8>(data).add(0x0C) as *const u32))
        }
    };
    boards::field(def, field).and_then(|id| boards::variant_struct(board, id, read)).ok().flatten().unwrap_or(0)
}
fn shown() -> Option<(u32, u32, u32)> {
    let defs = boards::defs().ok()?;
    let def = boards::definition(&defs, "UIInteractions").ok()?;
    let board = boards::system_board(def).ok().filter(|b| !b.is_null())?;
    Some((
        entries(&board, def, "InteractionChoiceHub", "choices", Some("active")),
        entries(&board, def, "DialogChoiceHubs", "choiceHubs", None),
        entries(&board, def, "LootData", "choices", Some("isActive")),
    ))
}

pub(super) fn tick() {
    if cvr_settings::fork_controls::current().swap_x_a == 0 {
        return;
    }
    let Some((interaction, dialogue, loot)) = shown() else { return };
    let to_take = interaction + dialogue + loot != 0;
    cvr_rig::vrik::xinput::publish_to_take(to_take, dialogue != 0);
    static LAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LAST.swap(to_take, std::sync::atomic::Ordering::Relaxed) != to_take {
        cvr_host::vlog!("[swap-xa] something to take: {to_take} (interaction {interaction}, dialogue {dialogue}, loot {loot})\n");
    }
}
