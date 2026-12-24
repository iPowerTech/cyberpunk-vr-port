# CyberpunkVR Port

A full 6DoF **VR mod for Cyberpunk 2077**. Both eyes are rendered by the engine itself, the headset is tracked
through OpenXR, and the motion controllers drive a full-body avatar with physics hands: you aim the real gun, pull
the magazine out by hand, swing the blade, grab the steering wheel and pick things up.

**Requires:** Cyberpunk 2077 **2.51** (PC) and an OpenXR runtime (SteamVR, Virtual Desktop, Meta Quest Link, Pico
Connect, VDXR, ...). The package is self-contained: no other mods are needed.

Repository: <https://github.com/dariulone/cyberpunk-vr-port>

> ⚠️ Experimental community mod. Not affiliated with CD PROJEKT RED. Use at your own risk and keep backups of your
> saves.

**Contents:** [New in 2.51.2](#new-in-2512) · [New in 2.51.1](#new-in-2511) · [Installation](#installation) · [Controls](#controls) · [Features](#features) ·
[Settings](#settings) · [Logs and uninstall](#logs-and-uninstall) · [Test hardware](#test-hardware) ·
[Donations](#donations) · [Credits](#credits)

## New in 2.51.2

This fork is **based on upstream 0.3.2** ([dariulone/cyberpunk-vr-port](https://github.com/dariulone/cyberpunk-vr-port)),
with the fork's own features kept: FSR 3, DLSS 5 NR and DFR, the controls, the dialogue on the wrist.

New in the fork:

- **ULTIMATE page:** color LUTs and picture look (exposure, contrast, saturation, bloom, debanding) on each eye's picture,
  without ReShade.
- **Your own ReShade shaders in the ULTIMATE page:** the port runs `.fx` files itself, each with its own switch and
  sliders. Neither shaders nor LUTs come with the port.
- **Monitor crop** (launcher): with one eye on the monitor, the game window takes a 1:1, 16:9 or 9:16 shape, ready to
  record.
- **AMDNR page: neural rendering on AMD Radeon. EXPERIMENTAL, NOT TESTED:** it has never run on a real Radeon.
  See [Neural rendering on AMD](#neural-rendering-on-amd-experimental-not-tested).
- **DFR:** the gaze is read once per frame, so both eyes sharpen the same place.

From upstream, 0.3.1 to 0.3.2:

- **VR perks, Mantis Blades and melee** reworked: finishers, wall climbing, parry, piercing blades; one swing counts once.
- **Shoulder healing, door touch panels, the 3D shard reader** and other mods' settings in the VR menu.
- **Fixes:** swapchain crashes, video memory leaks, the lasting invulnerability after Second Heart (affected saves are
  repaired on load), melee freezes, weapon sounds that kept looping.
- **The angle of the car's full lock** can be set, and quests can be untracked from the VR journal and map.

## New in 2.51.1

- **Cyberpunk 2077 2.51**, and upstream's 0.2.9 and 0.3.0 with the fork's own features kept (FSR 3, DLSS 5 NR and DFR,
  the controls, the dialogue on the wrist).
- **No more freezes of 1 to 3 seconds:** upstream's fix to the thread that shows the game's frames.
- **Picture fixes for 2.51:** exposure, underwater, reflections in the right eye, white fog from particles.
- **The game's own settings in the VR menu**, grouped and translated as in the game, and a button that takes a piece of
  cyberware off at the ripperdoc.
- **Body and weapons:** running and strafing hips, climbing, holsters, the crosshair of Smart weapons, a better
  two-handed hold of the SOR-22.
- **The view recenters on you** when you have taken the seat of a car or a motorcycle.
- **Limit FPS to the headset refresh rate** (F10 overlay): unticked, it now really lifts the game's limit.

## Installation

1. **Launch the game once without the mod**, get to the main menu and quit (the game writes its settings file).
2. **Extract the release archive into the game folder** — the one that contains `bin\` and `archive\`
   (for Steam: `steamapps\common\Cyberpunk 2077`).
3. **Start your OpenXR runtime, then launch the game.** In the small launcher window pick your headset and
   resolution and press *Start*.

The port starts itself through its own loader, `bin\x64\XINPUT9_1_0.dll` (it hands every controller call on to
Windows' own `xinput9_1_0.dll`); leave an earlier release's loader, `bin\x64\powrprof.dll`, where it is.
Another mod with its own `bin\x64\XINPUT9_1_0.dll` (an XInput wrapper such as x360ce) cannot sit beside it. Under
Proton or Wine add the loader to the launch options, as for RED4ext and CET: `WINEDLLOVERRIDES="xinput9_1_0=n,b" %command%`.

### Game settings that must be off in VR

The port turns these off at its first launch. If you skipped that (`first_launch=0`) or changed them later, turn them
off in the game's own *Settings*:

| Where | Off |
|---|---|
| *Graphics → Frame generation* | **Frame Generation** — DLSS (Multi) Frame Generation, FSR and XeSS alike; the port has its own, in its overlay |
| *Graphics → Basic* | **Lens Flare**, **Chromatic Aberration**, **Film Grain**, **Motion Blur**, **Depth of Field**, **Vignette** |
| *Graphics → Resolution scaling* | **Dynamic Resolution Scaling** (DLSS, DLAA, FSR and XeSS upscaling are fine) |
| *Video* | **VSync**, **Maximum FPS**, **HDR**, **NVIDIA Reflex** / Intel XeLL / AMD Anti-Lag |

## Controls

The controllers are merged into the game's own gamepad, so the game's *Settings → Key Bindings → Controller*
apply. The icons show the Meta Quest Touch controllers; other controllers use the buttons in the same places.
*To the stop* means the stick pushed all the way.

### General

| Input | Action |
|---|---|
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> + <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> 1.5&nbsp;s | Open / close the **VR menu** (a pulse at 1&nbsp;s: letting go then opens it too) |
| <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40">, the hand swept straight down | Open / close the **VR menu** (the launcher can put the swipe on the thumbrest or the left stick) |
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> 0.5 to 1.5&nbsp;s, then let go | **Pause menu** (a pulse says when; three pulses: held too long, nothing) |
| <img src="docs/controls/icons/menu.svg" alt="Menu button" height="40"> | The game's menu; held 0.4&nbsp;s, the world map (left controller on Touch, right on Steam Frame) |
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> + <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> click | **World map** |
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> + <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> / <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> | Previous / next tab in menus and on the map |
| <img src="docs/controls/icons/ls_press.svg" alt="D-pad modifier, held" height="40"> + <img src="docs/controls/icons/rs_up.svg" alt="Right stick up" height="40"> <img src="docs/controls/icons/rs_down.svg" alt="Right stick down" height="40"> <img src="docs/controls/icons/rs_left.svg" alt="Right stick left" height="40"> <img src="docs/controls/icons/rs_right.svg" alt="Right stick right" height="40"> to&nbsp;the&nbsp;stop | **D-pad** (quick slots, healing, phone, car, radio, dialogue lines) — see below |
| <img src="docs/controls/icons/a.svg" alt="A" height="40"> | Pick the dialogue line, on foot and in a vehicle |

**D-pad chord.** Hold the **modifier** and push the **right stick to the stop** in the direction you want. The
modifier is the **left stick clicked in**, or the **left thumbrest** (thumb resting on it for 0.2&nbsp;s) on Touch
controllers that have one. While the chord is held the right stick does not turn the camera. Released at once without
a direction, the left stick click is an ordinary L3 on foot and nothing in a vehicle. On PSVR2, touching Triangle is
the modifier; Steam Frame has its own D-pad and bumpers.

| D-pad | Tap | Held |
|---|---|---|
| Up | Use the selected consumable (heal) | |
| Down | Next objective; answer a call | Phone; reject a call |
| Left | Radio on / off; skip a dialogue line on foot | List of stations |
| Right | Call your vehicle; in a vehicle, the camera | Choose the vehicle |

The HUD shows every prompt with the controller's own buttons and chords. In **menus** and **braindances** the pad
is vanilla; the grips stand in for LB / RB in menus and braindances. A braindance does not turn or carry you: your head
and the right stick turn the view, and it changes place only when the recording has gone 5 m from it (F10, CONTROLS).

Keyboard:

| Key | Action |
|---|---|
| <img src="docs/controls/icons/key_f7.svg" alt="F7" height="40"> | Recenter the headset |
| <img src="docs/controls/icons/key_f8.svg" alt="F8" height="40"> | Game menus: full view or a small panel |
| <img src="docs/controls/icons/key_f10.svg" alt="F10" height="40"> / <img src="docs/controls/icons/key_insert.svg" alt="Insert" height="40"> | The settings overlay (in the headset and on the monitor) |
| <kbd>Home</kbd> | The port's tool windows (VR weapon grip, camera, belt, magazine tuner) and Dev Command Console |

### On foot

| Input | Action |
|---|---|
| <img src="docs/controls/icons/ls.svg" alt="Left stick" height="40"> | Move (fixed speed; *Analog movement* makes it follow the stick) |
| <img src="docs/controls/icons/ls_up.svg" alt="Left stick fully forward" height="40"> to&nbsp;the&nbsp;stop, held 0.2&nbsp;s | **Sprint** (F10 &rarr; CONTROLS can put it on the left stick's click or on a push of the right stick, where a second quick push dashes) |
| <img src="docs/controls/icons/rs_horizontal.svg" alt="Right stick left / right" height="40"> | Turn (snap or smooth) |
| <img src="docs/controls/icons/rs_up.svg" alt="Right stick fully up" height="40"> to&nbsp;the&nbsp;stop | **Dash** in the direction of the left stick |
| <img src="docs/controls/icons/rs_down.svg" alt="Right stick fully down" height="40"> to&nbsp;the&nbsp;stop | **Crouch** (or just squat in the room) |
| <img src="docs/controls/icons/a.svg" alt="A" height="40"> | Jump; **interact** while something to take or use is shown |
| <img src="docs/controls/icons/x.svg" alt="X" height="40"> | Reload |
| Both hands flicked up | Jump |
| <img src="docs/controls/icons/rt.svg" alt="Right trigger" height="40"> / <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> | Fire / aim (the left trigger also blocks with a melee weapon) |
| <img src="docs/controls/icons/holster.svg" alt="Hand at a holster" height="40"> + <img src="docs/controls/icons/rg.svg" alt="Grip" height="40"> | **Draw** a weapon from its place on the body; the grip held keeps it in the hand. Let go at the holster to put it away |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> on the weapon | Hold it with both hands |
| <img src="docs/controls/icons/y.svg" alt="Y" height="40"> tap | Next weapon |
| <img src="docs/controls/icons/y.svg" alt="Y" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> | **VR weapon wheel**: point at a weapon, cyberware, a grenade or a consumable and let go |
| <img src="docs/controls/icons/b.svg" alt="B" height="40"> weapon in hand | **Drop the magazine** (squeeze the free grip at the magazine to catch it) |
| <img src="docs/controls/icons/b.svg" alt="B" height="40"> empty hands | Draw / put away the **arm cyberware** |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> + <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> at the magazine | **Pull the magazine out** by hand |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> at the belt | With the magazine out, **take a new one** (or shells) and push it home |
| <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> at the slide or bolt | **Rack it**: pull back and let go (on some pistols the grip over the slide too) |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> + <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> on the pump | Pull back, push forward |
| <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> | **Release the slide** when it is locked back; open and close a break-action shotgun |
| <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> + <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> 0.5&nbsp;s | **Combat gadget** (grenade, projectile launcher): aimed while held, used on release |
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> + <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> 0.5&nbsp;s | **Cyberware ability** (Sandevistan, Berserk, overclock) |
| <img src="docs/controls/icons/ear_left.svg" alt="Left hand at the left ear" height="40"> + <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> | **Scanner** on / off — left controller at your left ear, squeeze the grip |
| <img src="docs/controls/icons/swing.svg" alt="Swing" height="40"> | **Melee**: swing a melee weapon — the hit lands along the blade; thrust to physically pierce and impale enemies |
| <img src="docs/controls/icons/rt.svg" alt="Right trigger" height="40"> + <img src="docs/controls/icons/swing.svg" alt="Swing" height="40"> | **VR Finisher**: hold trigger and slash/strike a marked vulnerable enemy (no camera takeover; 4 s slow-mo window) |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> + <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> near a marked enemy | **Savage Sling**: grab and lift a vulnerable enemy overhead with two hands, then swing and release to hurl them |
| <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> behind the left shoulder, past the ear (the ear is the scanner's) | **VR Shoulder Healing**: grab equipped inhaler (hold to mouth + **LT**), injector (**LT** to prime, jab into body), or instantly fire **Blood Pump** |
| <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> melee weapon in hand | **Quake / Superhero Landing** (blunt melee with Quake Lv. 3, or Berserk): click on the ground for **Quake**, or in midair for **Superhero Landing** |
| <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> + <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40">, <img src="docs/controls/icons/throw.svg" alt="Throw and open the grip" height="40"> | **Throw** a knife or a throwable weapon: hold the left trigger, take it in the right grip, throw and open the hand (with **Pounce**, press Trigger + Grip at range to dash to a marked target) |
| <img src="docs/controls/icons/squat.svg" alt="Squat" height="40"> | Squat in the room: crouch |

**With the scanner open:** the right stick up / down <img src="docs/controls/icons/rs.svg" alt="Right stick" height="26">
pages the quickhacks, **X** <img src="docs/controls/icons/x.svg" alt="X" height="26"> applies one, the right trigger
<img src="docs/controls/icons/rt.svg" alt="Right trigger" height="26"> tags the target, the right stick click
<img src="docs/controls/icons/rs_press.svg" alt="Right stick click" height="26"> changes the tab, and the left trigger
+ right stick <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="26"> + <img src="docs/controls/icons/rs.svg" alt="Right stick" height="26"> zooms.
In a vehicle, where the right trigger is the throttle, the right stick click tags and **Y** changes the tab.

**Hands:** close a grip on a loose object to pick it up, on a person or a body to take hold of them, on a ledge to
climb. Loot, food and drink are ringed when a hand points at them; grip and flick back to pull them to the hand.
Food and drink go into the inventory at the hip, or are eaten / drunk at the mouth. A fingertip presses the buttons of
screens, keypads and lift panels. A grenade is taken from the belt with a grip: click that hand's stick to pull the pin
(button types: hold its trigger), then throw it.

**Pointing:** the game offers what a free hand points its fingers at, wherever you look. A hand laid on a door or a
switch presses it, with no button; a grip on someone else's car, or on a bike, gets in. Your own car's doors are opened by
hand, and **A** gets in. F10 &rarr; CONTROLS &rarr; *Select what the hand points at* gives the choice back to the head.

**Dialogue:** the answers stand on a panel by the left wrist (in a car's front seats, on the dashboard). Point at one
with the right hand to highlight it, and push the fingertip into the highlighted one to take it; the stick and **A**
work as before. With left-handed controls the panel is on the right wrist and the left hand picks. F10 &rarr;
HUD, INTERACTIONS / DIALOGS &rarr; *Dialogue choices on the left wrist* off puts the list back in front.

**Two pistols:** **B** drops the right magazine, a tap of **Y** the left one; swing the hand down to load it.

### Driving

| Input | Action |
|---|---|
| <img src="docs/controls/icons/wheel_grab.svg" alt="Hand at the wheel" height="40"> + <img src="docs/controls/icons/lg.svg" alt="Left grip" height="40"> / <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> | **Grab the wheel** / the handlebars |
| <img src="docs/controls/icons/steer.svg" alt="Turn the wheel" height="40"> | **Steer** — tilt the line through both controllers (one hand: around the wheel's centre) |
| <img src="docs/controls/icons/x.svg" alt="X" height="40"> / <img src="docs/controls/icons/horn.svg" alt="Hand on the middle of the wheel" height="40"> | Horn — X, or a push of the hand on the middle of the wheel |
| <img src="docs/controls/icons/rt.svg" alt="Right trigger" height="40"> / <img src="docs/controls/icons/lt.svg" alt="Left trigger" height="40"> | Throttle / brake |
| <img src="docs/controls/icons/rt.svg" alt="Right trigger" height="40"> with a weapon drawn (**Y** draws it) | **Fire** — the left stick drives: forward is the throttle, back the brake |
| <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> rolled back on the bars | Motorcycle throttle |
| <img src="docs/controls/icons/rs_press.svg" alt="Right stick click (R3)" height="40"> | **Autodrive** on / off (with no weapon drawn) |
| <img src="docs/controls/icons/ls_press.svg" alt="Left stick click (L3)" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> + <img src="docs/controls/icons/rg.svg" alt="Right grip" height="40"> | **Radio**; held, the list of stations |
| <img src="docs/controls/icons/b.svg" alt="B" height="40"> <img src="docs/controls/icons/hold.svg" alt="held" height="40"> | **Get out** (a hold, so a stray press cannot throw you out at speed) |
| <img src="docs/controls/icons/a.svg" alt="A" height="40"> | Handbrake; picks the dialogue line while choices are shown |

Each hand is independent: hold the wheel with one and keep a gun in the other.

## Features

### 🖥️ Stereo and rendering

- **True stereo** — the second eye is a real engine view from its own position with its own projection, not a
  reprojected copy.
- **Each eye renders its own lens** — the exact off-centre field of view of your headset at full pixel density;
  fog, reflections, AO, shadows, particles, screens and holograms are corrected for each eye.
- **The eyes agree** — shadows, wind, reflections and exposure are shared, so nothing blinks or swims between them,
  and the exposure no longer swings when you turn your head.
- **Frame generation in VR** — NVIDIA optical flow + FidelityFX, FSR 3 interpolation or extrapolation, DLSS Frame
  Generation and ANR FG, with adaptive pacing and a performance overlay.
- **Upscalers per eye** — DLSS, DLAA, FSR 2 / 3 / 4 and XeSS, each eye with its own history; ray tracing works in
  both eyes. Experimental DLSS 5 Neural Rendering on each eye (RTX GPU, driver 616.64 or newer; the runtime comes
  in the package).
- **DFR: foveated Neural Rendering** — DLSS 5 NR only on a region of each eye that follows your gaze (eye tracking;
  without it the region stays on the lens axis), the rest of the eye keeps the game's DLSS picture: less GPU time for
  the neural render. Region size, edge blend and gaze smoothing in the **DFR** page of the F10 overlay and the VR menu.
- **ULTIMATE: your own look** — color LUTs (`.cube` or `.png`, put them in `cyberpunkvrport\luts`), exposure, contrast,
  local and adaptive contrast, saturation, bloom and debanding on each eye's picture, without ReShade. Off by default;
  in the **ULTIMATE** page of the F10 overlay and the VR menu. It also runs your own ReShade effects: put the `.fx` files in
  `cyberpunkvrport\reshade-shaders\Shaders` and their pictures in `cyberpunkvrport\reshade-shaders\Textures`. No LUT and
  no shader comes with the port.
- **GPU savers** — shared sun shadows; the HUD's video memory is kept in check.
- **Sharp signs and screens** — a 4K atlas for the world's signs and screens, its coverage normalized for VR.
- **Everything in stereo** — braindances, surveillance cameras, turrets, the Basilisk, sniper nests, third-person and
  external vehicle cameras.

### 🧍 Body and hands

- **Full-body avatar** — your body under your head, arm-length calibration, leg IK and real squats; optional
  full-body tracking with three Vive Trackers ([setup](src/Fbt/Game/README.md)) and finger tracking.
- **Physics hands** — they stop at walls and tables, push loose things away and lay their fingers on what they touch.
- **Native VR door touch panels** — embedded magnetic touch panels on moving door leaves across the base game and
  Phantom Liberty (touch & hold 0.25 s to open).
- **Native VR shoulder healing** — reach behind your left shoulder with Left Grip to draw an equipped inhaler
  (bring to mouth + Left Trigger), injector (Left Trigger to prime, then jab into your body), or trigger Blood Pump
  directly.
- **Pick up anything loose** — with its real weight: one hand lifts a little, two hands a lot; throw it with a swing.
- **Take hold of people** — by an arm, a leg or the head; drag and carry bodies with two hands.
- **Climbing, swimming and ladders** by hand.
- **Roomscale** — walk, lean and squat in the room; optional physical body rotation and physical crouch.
- **Takedowns, carrying and finishers** keep the avatar in the game's animation, then hand it back.

### 🔫 Weapons and combat

- **Aim with the real gun** — bullets and projectiles leave the muzzle; shotgun spread stays spread.
- **Recoil in the hands**, not the camera — every weapon kicks by its own amount.
- **Two-handed grip** — the support hand steadies the aim and cuts the kick.
- **Physical reload** — pull the magazine, push a new one home, rack the slide. All weapons tuned one by one,
  the Overture revolver with its cylinder, ejected cases and speedloader. The gun glows amber where it wants your
  hand next.
- **VR Perks Overhaul** — 48 perks adapted or verified for 6DoF VR with localized `[VR]` notes in all 19 languages on
  every perk card: interactive no-camera-takeover VR Finishers (Bladerunner, Live Wire, Act of Mercy, Pounce),
  two-hand overhead Savage Sling lift & throw, deliberate LT Focus + 5° Deadeye Silent Aim, diegetic Bolt cues,
  early magwell snap from reload-speed perks, 3D cover detection for Unexposed, and native R3 Quake / Superhero Landing.
- **Physical optics** — scopes are real lenses, sniper scopes see through their own camera, reflex sights stay on the
  bore.
- **Motion melee & PhysX piercing** — real swings deal the game's damage along the blade against people and mechs
  (with unified 7 m/s Twitch vs stagger reactions); physical blade thrusting penetrates honest PhysX skeletal hitboxes
  on a bone-local rail with viscous drag, spine coupling, wall pinning, and optional grip-release lodging.
- **Blade Protocol Mantis Blades & VR cyberware** — full native Rust Mantis Blades overhaul (independent per-hand flick
  deploy, hybrid free-arm blade with guns/katanas, wall cling/climb/slide/run/backflip/air-dive, 3D parry & bullet
  deflection, surface scratching, blade friction heat, arterial blood & Samurai Chiburi flick-cleaning), plus Gorilla
  Arms / Fists elbow IK, Monowire, and Projectile Launch System.
- **Holsters on the body** — hip, shoulder harness and chest sheath; a tactical belt with magazines and grenades you
  pull the pin of.
- **Throws** — knives fly where you looked, with gentle aim assistance.
- **Dual wield, left-handed mode, controller vibration**, and a VR weapon wheel.

### 🚗 Driving and movement

- **A real steering wheel** — grab the wheel and turn it with vehicle-class steering response curves (Sport, Standard,
  Heavy), horn on the hub, shoot from the car.
- **Motorcycles** — steer with the bars and lean.
- **Comfortable locomotion** — fixed-speed or analog movement, sprint, dash, snap or smooth turn, head- or
  hand-relative direction.

### 🎛️ HUD and interface

- **Native VR HUD** — every element placed, sized and shown where you want; world markers at their real depth in
  each eye.
- **The HUD speaks VR** — every prompt shows the controller's own buttons and chords.
- **VR menu** in the world — contacts, vehicles, radio, quick-access healing & gadget slots, the pause menu's pages,
  redesigned VR Settings, native Cyberpunk Game Settings, and **native VR Mod Settings** (Mod Settings, Native
  Settings UI, and MCM v2 under *Game → Mod Settings*).
- **3D VR Shard Reader** — read, crack, and scroll shards directly in world space with thumbstick or drag scrolling.
- **Settings overlay in the headset**, live, without pausing the game.
- **UI fitted to the square view** — phone, radio, vehicle list, dialogue choices, tutorials and loot.
- **VR smoking** — a real cigarette and lighter, with the game's own smoke and sound.

### 🥽 Headsets

- **19 headsets, 188 resolutions** shaped to each headset's lenses, picked in the launcher: Quest 2 / 3 / 3S,
  Pico 4 / 4 Ultra, Valve Index, Steam Frame, PSVR2, Pimax Crystal and Dream Air, Bigscreen Beyond 2 / 2e,
  HP Reverb G2, MeganeX superlight 8K, Samsung Galaxy XR, HTC Vive / Vive Pro.
- **OpenXR and SteamVR** runtimes; native Steam Frame and PSVR2 Sense controller profiles.

## Settings

Every setting is in the **VR menu → Settings** and in the **F10 overlay** (point, click and drag with the
controllers): world scale and IPD, stereo, frame generation, HUD, controls, avatar and calibration, driving.
They are saved in `cyberpunkvrport\config\vrport.ini`.

Under **Display → Signs and screens**, **World UI atlas** adjusts the resolution of street signs, ads
and other in-world screens. Restart the game to apply a change. The menu shows VRAM for the shared
texture and how much it adds over 2K. The separate 2048 target stays unchanged. VR coverage normalization
(`xr_world_ui_coverage_fix=1`) is enabled by default to keep signs sharp in the center of view without
popping at the lens edges.

| Atlas | Shared texture | Extra VRAM over stock |
| --- | --- | --- |
| 2K (stock, atlas hooks off) | 16 MiB | 0 MiB |
| 4K (default) | 64 MiB | 48 MiB |
| 6K | 144 MiB | 128 MiB |
| 8K | 256 MiB | 240 MiB |

Larger sizes can cost GPU time when screens repaint. The corresponding `xr_world_ui_atlas` values
in `vrport.ini` are `2048`, `4096`, `6144` and `8192`.

The launcher, shown before the game starts, picks the headset and the resolution and has a **DEBUG** switch: leave
it off for play, it is for bug reports. Its **Monitor crop** shapes the game window (1:1, 16:9 or 9:16) when the monitor
shows one eye. Record it with a *window* capture: a recorder that hooks the game (OBS *Game Capture*) gets a stretched
picture.

### Neural rendering on AMD (EXPERIMENTAL, NOT TESTED)

On a Radeon the F10 overlay shows an **AMDNR** page in place of DLSS5-NR. It is meant for the RX 9000 and RX 7000 and has
**never been tested on a real Radeon**: it may not work at all. It is off at every launch.

1. The one-click installer adds the AMD runtime (`cyberpunkvrport\amdnr`) when it finds a Radeon and no NVIDIA card.
2. Run `cyberpunkvrport\amdnr\make_model.bat` and choose your own copy of NVIDIA's `nvngx_dlssnr.dll` (310.9.16 or
   310.8.0). The network's model is made from it on your PC; the installer contains neither the model nor that DLL for a
   Radeon.
3. Turn FSR 3 or FSR 4 on in the game, then tick *AMD Neural Render* in the AMDNR page.

## Logs and uninstall

- `Cyberpunk 2077\cyberpunkvrport\log\cyberpunkvrport.log` — the port's log; attach it to a bug report. Tick
  **DEBUG** in the launcher for a detailed one.
- To uninstall, run `UNINSTALL.bat`, extracted into the game folder with the mod.

## Test hardware

- Headset: PICO 4 (via VDXR); also Meta Quest 3 (via Steam Link and VDXR)
- CPU: AMD Ryzen 7 5800X
- GPU: NVIDIA RTX 5070 Ti
- RAM: 32 GB DDR4
- OS: Windows 11 Pro 25H2 (26200)

## Donations

Donating is your personal choice. It speeds up development and makes new features possible — nobody is forcing you
to do it.

- <https://boosty.to/dariulone>
- <https://dalink.to/dariulone>

| | |
|---|---|
| USDT TRC20 | `TRgmDeRcFumXvsSRqYV5kQAqRAvoFKXJCt` |
| USDT BEP20 | `0x4638c6580d1e684bdc60a1c415e5cb1522b66942` |
| TRX | `TRgmDeRcFumXvsSRqYV5kQAqRAvoFKXJCt` |
| BTC | `13AfpBwZvaezf36FmpjtENHTXjYcnzEsze` |

## Credits

The port stands on the community's frameworks and tools. It no longer needs them installed, but it would not exist
without them:

- **[RED4ext](https://github.com/WopsS/RED4ext) / [RED4ext.SDK](https://github.com/WopsS/RED4ext.SDK)** — the
  engine's reverse-engineered types, RTTI and plugin model the port is built on.
- **[Cyber Engine Tweaks](https://github.com/maximegmd/CyberEngineTweaks)** — the scripting host the port's mods
  were first written for, and the TweakDB record names (`tweakdbstr.kark`, GPL-3.0) the port reads.
- **[redscript](https://github.com/jac3km4/redscript)** — the script compiler and language the port's game scripts
  were written in.
- **[ArchiveXL](https://github.com/psiberx/cp2077-archive-xl)** — the archive manifest format the port applies to its
  own archive.
- **[TweakXL](https://github.com/psiberx/cp2077-tweak-xl)** — the TweakDB record format of the port's records.
- **[WolvenKit](https://github.com/WolvenKit/WolvenKit)** — the modding toolkit every asset of the port was made with:
  archives, meshes, entities, animations and textures.

People:

- **[ClarkCheekyKent / CheekyFoveatedDLSS](https://github.com/ClarkCheekyKent/CheekyFoveatedDLSS)** —
  foveated DLSS research and the initial comparison backend.
- **[iPowerTech](https://github.com/iPowerTech/cyberpunk-vr-port)** — physical wheel steering, vehicle controls,
  shooting while driving, DLSS 5 Neural Rendering, and spatial Foveated Neural Rendering.
- **skuzza-os (Vodka)** — DLSS 5 Neural Rendering Ratio Resolve and openNR performance optimization techniques.
- **Inturio** (*Blade Protocol VR — Mantis Overhaul*) — original design and mechanics behind the native Rust Mantis
  Blades overhaul: independent flick deploy, hybrid free-arm blades, wall climbing/sliding/backflips, 3D blade parry &
  bullet deflection, blade heat, blood/Chiburi flick-cleaning, and world surface scratching.
- **professorx417** (*Immersive VR Healing*) — original design and reference behind the native Rust behind-the-shoulder VR
  healing workflow (inhaler to mouth, primed body-jab injector, and instant Blood Pump).
- **[rthardin](https://github.com/rthardin)** — eye-tracked foveated DLSS Ray Reconstruction, foveated RT / Path
  Tracing / RTXDI shaders, AO/Fog/LightBuffers foveation, unified foveated regions, frame-start live gaze latch &
  saccade filtering, and screen-pass VRS optimizations.
- **[Jorres](https://github.com/Jorres)** — VR menu laser pointer between buttons, 4K World UI shared atlas & VR
  coverage normalization, VR wardrobe preview & interaction fixes, VR phone menu shortcuts, and World Map safety
  guards.
- **[ENZO69](https://github.com/ENZO69)** — foveated RT local shadows (`xr_shadow_checker`) and `DispatchRays` GPU
  profiler attribution.
- **[dabinn](https://github.com/dabinn/cyberpunk-vr-port)** — substantial work on weapon aiming, head aim and
  renderer stability; fixes adapted from his fork.
- **[Ajson44](https://github.com/Ajson44/cyberpunk-vr-port)** — extensive work on story progression, scripted
  cameras and quest interaction research.
- **[tig3rmast3r / OFXR Bridge](https://github.com/tig3rmast3r/OFXR-Bridge)** — open VR frame-generation research
  used as a reference for the native implementation.
- **[satyaloka93](https://github.com/satyaloka93)** — PlayStation VR2 support (controls, haptics, Sense input),
  frame generation and stereo DLSS work, the aiming dot in both eyes under engine stereo, configurable OpenXR /
  Toolkit haptics with per-hand feedback, and scope DLSS / Ray Reconstruction kept apart from the eyes' with
  full-resolution optics.
- **[Syncher-source](https://github.com/Syncher-source)** — finger tracking from OpenXR hand tracking, full-body
  tracking with Vive trackers, the HUD kept in front of the world and out of the hands' way, automatic recentering
  when the headset is put back on.
- **[EffinexX](https://github.com/EffinexX)** — the arm launcher's aim dot, lock-on markers for every smart weapon,
  the overlay's input capture with a resting grip, motorcycle steering with the bars and body lean, and the triggers
  and scanner reaching the game in camera takeovers and the sniper nest.
- **[Louspirit](https://github.com/Louspirit)** — B toggles the equipped arm cyberware from empty hands.
- **[ElvioRibeiro](https://github.com/ElvioRibeiro)** — the VRIK hands no longer freeze with low Windows memory
  allocations.
- **[Atroxit](https://github.com/Atroxit)** — AMD Radeon fixes, FidelityFX frame generation and GPU telemetry,
  foveated FSR, X3D V-Cache affinity and the PSO cache.
- **[Kenney](https://kenney.nl/assets/input-prompts)** — the controller and keyboard glyphs in *Controls* (Input
  Prompts, CC0); the VR gesture icons are drawn to match (`tools/controls_icons/make_icons.py`).
- **[mochizuki0323 / DLSSNR-AMD](https://gitlab.com/mochizuki0323/DLSSNR-AMD)** — the runtime behind the AMDNR page (MIT).
- **[Apex Neural Rendering](https://github.com/apex-compute/ANR)** — the ANR FG frame generation model, shipped
  unchanged beside the plugin.
