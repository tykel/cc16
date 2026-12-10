# cc16

An optimizing C compiler (Practical C99) targeting the **Chip16 VM** via `as16`.

## Features

- Zero-dependency Rust implementation (`cargo build`, `cargo test`).
- Built-in C preprocessor (`#include`, `#define`, `#`/`##`, variadic macros, 64-bit `#if`).
- Practical C99 frontend (`IP16`: 8-bit `char`, 16-bit `short`/`int`/pointers, structs/unions/bitfields, variadic functions, designated initializers, compound literals).
- Split-stack register ABI (`SP` `0xFDF0↑` for `CALL`/`RET` and callee-saved `PUSH`/`POP`; invariant `RF` `0xFDF0↓` software data stack; `R0`–`R3` args).
- SSA middle-end with `-O0`/`-O1`/`-O2` passes (`mem2reg`, SCCP, GVN, LICM, inlining, DCE) and George & Appel Iterated Register Coalescing (IRC) over `R0`–`RE`.
- Chip16 hardware intrinsics (`<chip16.h>`), `volatile` MMIO, basic `__asm__("...")`, `crt0`/runtime, and lazy-linked mini-libc.

## Usage

```sh
cc16 -o game.c16 main.c
cc16 -O2 -S -o main.s main.c
cc16 -c -o util.o16 util.c
cc16 -E main.c
```

## Examples

- `examples/hello_sprite.c` — Interactive sprite movement + `snprintf` status buffer.
- `examples/pong.c` — Classic Pong using Chip16 hardware `DRW` C-flag collision and ADSR synth.
- `examples/demo_vortex.c` — **HYPER-VORTEX**: Full-screen 320×240 @ 60 FPS demoscene production (dual-layer hardware-flipped moiré wormhole tunnel, 24-bit cosine palette cycling, real-time 3D morphing geometry, starfield, drop-shadow sine-wave scroller, and 4-channel synthwave chiptune tracker).
- `examples/demo_raycast.c` — **LABYRINTH-16**: Real-time 320×240 3D textured/beveled DDA raycaster with zero-SMC vertical strip blitting, torchlight palette flicker, Z-buffered 3D billboarding energy crystal, live 2D radar minimap, and autonomous/interactive first-person camera.
- `examples/demo_worms.c` — **WORMS-QT16**: Worms-style fully destructible non-heightmap terrain demo (natural stone arches, floating islands, hollow caverns) backed by a 5×3 forest of 64×64 dynamic Quadtrees with on-demand splitting/coarsening, pixel-exact charred craters, free launch-point movement, gravity-affected ballistic missiles + trajectory preview, 3 maps, 3 weapons, and a live Quadtree debug wireframe overlay (`Select`).
- `examples/demo_physics.c` — **PHYSX-16**: Interactive 60 FPS Q12.4 fixed-point Verlet + pressure + distance-constraint physics lab (pressure-inflated softbody jelly, articulated ragdoll pinball gauntlet, and tearable shaded silk cloth with wrecking ball).
- `examples/demo_raytrace.c` — **PATH-16**: Offline 320×240 grayscale Monte Carlo path tracer in Q4.12 fixed-point with Next Event Estimation, bounded N bounces (default 5), stratified multi-sampling (default 8 SPP), single ceiling area light, matte/mirror/brushed-metal/Fresnel-glass materials, Reinhard tone mapping, gamma 2.0, and selectable Bayer 4×4 / Floyd-Steinberg / flat dithering.
- `examples/demo_desktop.c` — **DESK-16 (CHIP-OS 16)**: Interactive 60 FPS desktop GUI showcasing Chip16 v2.0 mouse and keyboard MMIO (`0xFFF4`–`0xFFFD`), featuring a Z-ordered window manager, movable/resizable **TERM-16** terminal (scrollback, scroll wheel, Tab completion, command history, 24 built-in commands), **PAINT-16** 120×72 pixel canvas, live **IO-MON** 3-key rollover/modifier/mouse telemetry window, desktop icons, right-click context menu, taskbar, and 4 switchable themes.
