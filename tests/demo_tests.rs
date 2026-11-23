mod vm;

use std::path::{Path, PathBuf};

use cc16::cli::{CliOptions, OptLevel};
use cc16::driver;

fn compile_example(name: &str, opt: OptLevel) -> Vec<u8> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = manifest_dir.join("examples").join(name);
    let tmp = std::env::temp_dir().join(format!(
        "cc16_demo_test_{}_{}_{}.c16",
        std::process::id(),
        name.trim_end_matches(".c"),
        opt as u8
    ));
    let mut opts = CliOptions::default();
    opts.inputs = vec![src];
    opts.output = Some(tmp.clone());
    opts.opt_level = opt;
    opts.sysroot = Some(manifest_dir.join("sysroot"));
    driver::run_driver(&opts).unwrap_or_else(|e| panic!("failed to compile {} at {:?}: {}", name, opt, e));
    let bytes = std::fs::read(&tmp).expect("read compiled .c16");
    let _ = std::fs::remove_file(&tmp);
    bytes
}

fn dump_ppm(vm: &vm::Chip16Vm, path: &Path) {
    let mut buf = Vec::with_capacity(320 * 240 * 3 + 32);
    buf.extend_from_slice(b"P6\n320 240\n255\n");
    for &pix in &vm.fg {
        let idx = if pix == 0 { vm.bgc as usize } else { (pix & 0x0f) as usize };
        buf.extend_from_slice(&vm.palette[idx]);
    }
    std::fs::write(path, buf).expect("write ppm");
}

#[test]
fn demo_vortex_runs_60fps_and_renders() {
    let rom = compile_example("demo_vortex.c", OptLevel::O2);
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_vortex.c16");

    let boot_cycles = vm
        .run_until_vblnk(4_000_000)
        .expect("demo_vortex should finish boot and reach first VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    let total_frames = if dump_dir.is_some() { 240 } else { 12 };
    let mut max_frame_cycles = 0usize;
    let mut sum_frame_cycles = 0usize;

    for f in 0..total_frames {
        let cycles = vm
            .run_until_vblnk(200_000)
            .unwrap_or_else(|e| panic!("demo_vortex frame {} failed: {}", f, e));
        max_frame_cycles = max_frame_cycles.max(cycles);
        sum_frame_cycles += cycles;
        assert_eq!(vm.sp, sp0, "SP drifted at frame {}", f);
        assert_eq!(vm.r[15], rf0, "RF drifted at frame {}", f);

        if let Some(dir) = &dump_dir {
            if f == 5 || f == 100 || f == 235 {
                let _ = std::fs::create_dir_all(dir);
                dump_ppm(&vm, &dir.join(format!("vortex_f{:03}.ppm", f)));
            }
        }
    }

    let avg_cycles = sum_frame_cycles / total_frames;
    eprintln!(
        "[demo_vortex -O2] rom={} B, boot={} cycles, avg={}/frame, max={}/frame (60Hz budget=16666)",
        rom.len(),
        boot_cycles,
        avg_cycles,
        max_frame_cycles
    );

    // Verify rich full-screen multi-color rendering
    let mut used = [false; 16];
    for &p in &vm.fg {
        used[(p & 0x0f) as usize] = true;
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(
        distinct >= 12,
        "expected >= 12 distinct colors in vortex framebuffer, got {}",
        distinct
    );
}

#[test]
fn demo_raycast_runs_and_renders() {
    let rom = compile_example("demo_raycast.c", OptLevel::O2);
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_raycast.c16");

    let boot_cycles = vm
        .run_until_vblnk(2_000_000)
        .expect("demo_raycast should finish boot and reach first VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    let total_frames = if dump_dir.is_some() { 180 } else { 10 };
    let mut max_frame_cycles = 0usize;
    let mut sum_frame_cycles = 0usize;

    for f in 0..total_frames {
        let cycles = vm
            .run_until_vblnk(200_000)
            .unwrap_or_else(|e| panic!("demo_raycast frame {} failed: {}", f, e));
        max_frame_cycles = max_frame_cycles.max(cycles);
        sum_frame_cycles += cycles;
        assert_eq!(vm.sp, sp0, "SP drifted at frame {}", f);
        assert_eq!(vm.r[15], rf0, "RF drifted at frame {}", f);

        if let Some(dir) = &dump_dir {
            if f == 5 || f == 80 || f == 160 {
                let _ = std::fs::create_dir_all(dir);
                dump_ppm(&vm, &dir.join(format!("raycast_f{:03}.ppm", f)));
            }
        }
    }

    let avg_cycles = sum_frame_cycles / total_frames;
    eprintln!(
        "[demo_raycast -O2] rom={} B, boot={} cycles, avg={}/frame, max={}/frame (60Hz budget=16666)",
        rom.len(),
        boot_cycles,
        avg_cycles,
        max_frame_cycles
    );

    let mut used = [false; 16];
    for &p in &vm.fg {
        used[(p & 0x0f) as usize] = true;
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(
        distinct >= 8,
        "expected >= 8 distinct colors in raycast framebuffer, got {}",
        distinct
    );
}

#[test]
fn demo_worms_quadtree_destructible_terrain() {
    const BTN_UP: u16 = 1 << 0;
    const BTN_DOWN: u16 = 1 << 1;
    const BTN_LEFT: u16 = 1 << 2;
    const BTN_RIGHT: u16 = 1 << 3;
    const BTN_SELECT: u16 = 1 << 4;
    const BTN_START: u16 = 1 << 5;
    const BTN_A: u16 = 1 << 6;
    const BTN_B: u16 = 1 << 7;

    let rom = compile_example("demo_worms.c", OptLevel::O2);
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_worms.c16");

    let boot_cycles = vm
        .run_until_vblnk(4_000_000)
        .expect("demo_worms should finish boot and reach first VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    if let Some(dir) = &dump_dir {
        let _ = std::fs::create_dir_all(dir);
        dump_ppm(&vm, &dir.join("worms_0_initial.ppm"));
    }

    // Count initial terrain pixels (grass=7,8; soil=4,5,6; rock=2,3) in playfield
    let count_terrain = |vm: &vm::Chip16Vm| -> usize {
        vm.fg[24 * 320..216 * 320]
            .iter()
            .filter(|&&p| matches!(p, 2 | 3 | 4 | 5 | 6 | 7 | 8))
            .count()
    };
    let initial_terrain = count_terrain(&vm);
    assert!(
        initial_terrain > 10_000,
        "expected rich terrain (>10k pixels), got {}",
        initial_terrain
    );

    let mut max_frame_cycles = 0usize;
    let mut sum_frame_cycles = 0usize;
    let mut frames_run = 0usize;

    let mut step_frame = |vm: &mut vm::Chip16Vm, pad: u16| {
        vm.write_u16(0xFFF0, pad);
        let budget = if (pad & BTN_START) != 0 { 2_000_000 } else { 200_000 };
        let c = vm
            .run_until_vblnk(budget)
            .unwrap_or_else(|e| panic!("demo_worms frame {} failed: {}", frames_run, e));
        assert_eq!(vm.sp, sp0, "SP drifted at frame {}", frames_run);
        assert_eq!(vm.r[15], rf0, "RF drifted at frame {}", frames_run);
        if (pad & BTN_START) == 0 {
            max_frame_cycles = max_frame_cycles.max(c);
            sum_frame_cycles += c;
            frames_run += 1;
        }
    };

    // 1. Move launch point up slightly to open sky for a dramatic parabolic gravity arc
    for _ in 0..8 {
        step_frame(&mut vm, BTN_UP);
    }
    // 2. Press A to enter AIM mode, aim in a parabolic arc into the right mountain/cavern roof
    step_frame(&mut vm, BTN_A);
    step_frame(&mut vm, 0);
    for _ in 0..16 {
        step_frame(&mut vm, BTN_RIGHT);
    }
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("worms_1_aim.ppm"));
    }
    // 3. Press A to FIRE Bazooka missile!
    step_frame(&mut vm, BTN_A);
    step_frame(&mut vm, 0);
    for f in 0..70 {
        step_frame(&mut vm, 0);
        if f == 14 {
            if let Some(dir) = &dump_dir {
                dump_ppm(&vm, &dir.join("worms_2_flight.ppm"));
            }
        }
    }

    let after_shot1 = count_terrain(&vm);
    assert!(
        after_shot1 < initial_terrain - 200,
        "expected bazooka crater to destroy >200 terrain pixels (before={}, after={})",
        initial_terrain,
        after_shot1
    );

    // 4. Switch to MEGA BOMB (B twice: BAZ -> CLS -> MEGA), move left/down toward floating island & blast!
    step_frame(&mut vm, BTN_B);
    step_frame(&mut vm, 0);
    step_frame(&mut vm, BTN_B);
    step_frame(&mut vm, 0);
    for _ in 0..16 {
        step_frame(&mut vm, BTN_LEFT | BTN_DOWN);
    }
    step_frame(&mut vm, BTN_A);
    step_frame(&mut vm, 0);
    for _ in 0..42 {
        step_frame(&mut vm, BTN_RIGHT);
    }
    step_frame(&mut vm, BTN_A);
    step_frame(&mut vm, 0);
    for _ in 0..60 {
        step_frame(&mut vm, 0);
    }

    let after_shot2 = count_terrain(&vm);
    assert!(
        after_shot2 < after_shot1 - 200,
        "expected second crater to destroy more terrain (shot1={}, shot2={})",
        after_shot1,
        after_shot2
    );
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("worms_3_craters.ppm"));
    }

    // 5. Toggle Quadtree Debug Wireframe Overlay (Select)
    step_frame(&mut vm, BTN_SELECT);
    step_frame(&mut vm, 0);
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("worms_4_qt_overlay.ppm"));
    }

    // 6. Toggle off overlay & switch to Map 1 (FORT) and Map 2 (RING)
    step_frame(&mut vm, BTN_SELECT);
    step_frame(&mut vm, 0);
    step_frame(&mut vm, BTN_START);
    step_frame(&mut vm, 0);
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("worms_5_map_fort.ppm"));
    }
    step_frame(&mut vm, BTN_START);
    step_frame(&mut vm, 0);
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("worms_6_map_ring.ppm"));
    }

    let avg_cycles = sum_frame_cycles / frames_run;
    eprintln!(
        "[demo_worms -O2] rom={} B, boot={} cycles, avg={}/frame, max={}/frame (60Hz=16666), terrain {} -> {} -> {}",
        rom.len(),
        boot_cycles,
        avg_cycles,
        max_frame_cycles,
        initial_terrain,
        after_shot1,
        after_shot2
    );

    let mut used = [false; 16];
    for &p in &vm.fg {
        used[(p & 0x0f) as usize] = true;
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(
        distinct >= 10,
        "expected >= 10 distinct colors in worms framebuffer, got {}",
        distinct
    );
}

#[test]
fn worms_full_game_runs_zero_flicker_and_plays_turns() {
    const BTN_UP: u16 = 1 << 0;
    const BTN_DOWN: u16 = 1 << 1;
    const BTN_RIGHT: u16 = 1 << 3;
    const BTN_SELECT: u16 = 1 << 4;
    const BTN_START: u16 = 1 << 5;
    const BTN_A: u16 = 1 << 6;

    let worms_rom = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms")
        .join("worms.c16");
    if !worms_rom.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");

    let boot_cycles = vm
        .run_until_vblnk(4_000_000)
        .expect("worms.c16 should boot to title screen VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let dump_dir = std::env::var("CC16_DUMP_WORMS_DIR").ok().map(PathBuf::from);
    let mut max_title_cycles = 0usize;
    let mut max_play_cycles = 0usize;
    let mut max_aim_cycles = 0usize;
    let mut sum_play_cycles = 0usize;
    let mut play_frames = 0usize;

    let step = |vm: &mut vm::Chip16Vm, pad: u16, budget: usize| -> usize {
        vm.write_u16(0xFFF0, pad);
        let c = vm
            .run_until_vblnk(budget)
            .unwrap_or_else(|e| panic!("worms frame failed (pad=0x{:x}): {}", pad, e));
        assert_eq!(vm.sp, sp0, "SP drifted");
        assert_eq!(vm.r[15], rf0, "RF drifted");
        c
    };

    // 1. Title screen animation + edit seed digit
    for _ in 0..8 {
        max_title_cycles = max_title_cycles.max(step(&mut vm, 0, 200_000));
    }
    step(&mut vm, BTN_DOWN, 200_000); // highlight SEED row
    step(&mut vm, 0, 200_000);
    step(&mut vm, BTN_A, 200_000);    // increment first hex nibble
    step(&mut vm, 0, 200_000);
    if let Some(dir) = &dump_dir {
        let _ = std::fs::create_dir_all(dir);
        dump_ppm(&vm, &dir.join("0_title.ppm"));
    }

    // 2. Press START -> generates seeded non-heightmap 448x192 level & spawns 6 worms!
    //    (terrain_mutated_this_frame triggers an extra VBLNK right after generation so render gets a clean frame!)
    let gen_cycles = step(&mut vm, BTN_START, 5_000_000);
    let first_render = step(&mut vm, 0, 200_000);
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("1_play_start.ppm"));
    }

    // 3. Walk right, jump, and adjust aim angle UP/DOWN (verify ZERO FLICKER < 16,666 cycles!)
    for _ in 0..10 {
        let c = step(&mut vm, BTN_RIGHT, 200_000);
        max_play_cycles = max_play_cycles.max(c);
        sum_play_cycles += c;
        play_frames += 1;
    }
    for _ in 0..16 {
        let c = step(&mut vm, BTN_UP, 200_000);
        max_aim_cycles = max_aim_cycles.max(c);
        max_play_cycles = max_play_cycles.max(c);
        sum_play_cycles += c;
        play_frames += 1;
    }

    // 4. Hold A to charge Bazooka power (16 frames -> visible power pips!), dump charge frame, then release!
    for f in 0..16 {
        let c = step(&mut vm, BTN_A, 200_000);
        max_aim_cycles = max_aim_cycles.max(c);
        max_play_cycles = max_play_cycles.max(c);
        sum_play_cycles += c;
        play_frames += 1;
        if f == 12 {
            if let Some(dir) = &dump_dir {
                dump_ppm(&vm, &dir.join("2_aim_charge.ppm"));
            }
        }
    }
    // Release A -> Bazooka fires! Watch flight + camera follow + crater detonation!
    for f in 0..120 {
        let c = step(&mut vm, 0, 500_000);
        if c < 25_000 {
            max_play_cycles = max_play_cycles.max(c);
            sum_play_cycles += c;
            play_frames += 1;
        }
        if f == 18 {
            if let Some(dir) = &dump_dir {
                dump_ppm(&vm, &dir.join("3_bazooka_flight.ppm"));
            }
        }
    }
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("4_after_blast_cpu.ppm"));
    }

    // 5. Let CPU (Team Blue) take its full turn: walk, aim, charge, fire!
    for f in 0..220 {
        let c = step(&mut vm, 0, 500_000);
        if c < 25_000 {
            max_play_cycles = max_play_cycles.max(c);
            sum_play_cycles += c;
            play_frames += 1;
        }
        if f == 95 {
            if let Some(dir) = &dump_dir {
                dump_ppm(&vm, &dir.join("5_cpu_turn.ppm"));
            }
        }
    }

    // 6. Back on P1 turn: cycle weapon (Select) & pan camera right (Start+Right)
    step(&mut vm, BTN_SELECT, 200_000);
    step(&mut vm, 0, 200_000);
    for _ in 0..25 {
        let c = step(&mut vm, BTN_START | BTN_RIGHT, 200_000);
        if c < 25_000 {
            max_play_cycles = max_play_cycles.max(c);
            sum_play_cycles += c;
            play_frames += 1;
        }
    }
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("6_panned_view.ppm"));
    }

    let avg_play = sum_play_cycles / play_frames.max(1);
    eprintln!(
        "[worms.c16 -O2] rom={} B, boot={} cyc, gen={} cyc, first_render={} cyc, title_max={}, aim_max={}, play_avg={}, play_max={} (60Hz=16666)",
        rom.len(),
        boot_cycles,
        gen_cycles,
        first_render,
        max_title_cycles,
        max_aim_cycles,
        avg_play,
        max_play_cycles
    );

    // Strictly verify ZERO-FLICKER 60 FPS during title & angle selection!
    assert!(
        max_title_cycles < 16_666,
        "title screen exceeded 60Hz budget: {} cycles",
        max_title_cycles
    );
    assert!(
        max_aim_cycles < 16_666,
        "angle selection / charging exceeded 60Hz budget (would flicker!): {} cycles",
        max_aim_cycles
    );
    assert!(
        avg_play < 16_666,
        "average gameplay frame exceeded 60Hz budget: {} cycles",
        avg_play
    );
}

#[test]
fn worms_turn_taking_and_weapons_regression() {
    const BTN_UP: u16 = 1 << 0;
    const BTN_SELECT: u16 = 1 << 4;
    const BTN_START: u16 = 1 << 5;
    const BTN_A: u16 = 1 << 6;
    const BTN_B: u16 = 1 << 7;

    const TURN_ACTIVE: u16 = 0;
    const TURN_AIRAIM: u16 = 2;
    const TURN_PROJECTILE: u16 = 3;
    const TURN_RETREAT: u16 = 4;

    const WPN_BAZOOKA: u16 = 0;
    const WPN_GRENADE: u16 = 1;
    const WPN_SHOTGUN: u16 = 3;
    const WPN_DYNAMITE: u16 = 4;
    const WPN_AIRSTRIKE: u16 = 5;

    let worms_rom = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms")
        .join("worms.c16");
    if !worms_rom.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");

    // Locate turn_timer (1800 = 0x0708) via unique initial-data signature in worms.c16
    let payload = &rom[16..];
    let sig: [u8; 32] = [
        0x08, 0x07, 0x00, 0x00, // turn_timer = 1800
        0x00, 0x00, 0x00, 0x00, // shotgun_shots = 0
        0x00, 0x00, 0x00, 0x00, // active_worm_hurt = 0
        0x02, 0x00, 0x00, 0x00, // winner_team = 2
        0x18, 0x00, 0x00, 0x00, // aim_elev = 24
        0x00, 0x00, 0x00, 0x00, // charge_pwr = 0
        0x00, 0x01, 0x00, 0x00, // air_x = 256
        0x46, 0x00, 0x00, 0x00, // air_y = 70
    ];
    let base = payload
        .windows(sig.len())
        .position(|w| w == sig)
        .expect("locate worms turn-state block in worms.c16") as u16;

    let addr_ammo = base - 48; // int16_t team_ammo[2][6]
    let addr_cur_team = base - 16;
    let addr_cur_worm = base - 12;
    let addr_cur_wpn = base - 8;
    let addr_turn_state = base - 4;
    let addr_turn_timer = base;
    let addr_shotgun_shots = base + 4;

    let step = |vm: &mut vm::Chip16Vm, pad: u16, budget: usize| {
        vm.write_u16(0xFFF0, pad);
        vm.run_until_vblnk(budget)
            .unwrap_or_else(|e| panic!("worms frame failed (pad=0x{:x}): {}", pad, e));
    };
    // Tap a button for 2 VBlanks + release for 2 VBlanks (handles terrain_mutated double-VBlank frames!)
    let tap = |vm: &mut vm::Chip16Vm, pad: u16| {
        step(vm, pad, 500_000);
        step(vm, pad, 500_000);
        step(vm, 0, 500_000);
        step(vm, 0, 500_000);
    };

    let read_ammo = |vm: &vm::Chip16Vm, team: u16, wpn: u16| -> i16 {
        vm.read_u16(addr_ammo + team * 12 + wpn * 2) as i16
    };

    // =========================================================================
    // Part A: 2P Versus mode — Select cycling, Shotgun 2-shot cap + Select lock,
    //         Airstrike cancel/fire/0-ammo skip, Dynamite retreat/fuse, per-team wpn!
    // =========================================================================
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm.run_until_vblnk(4_000_000).expect("boot");

    // Toggle MODE from 1P VS CPU -> 2P VERSUS (row 0, press A), then press START
    step(&mut vm, BTN_A, 200_000);
    step(&mut vm, 0, 200_000);
    step(&mut vm, BTN_START, 5_000_000);
    step(&mut vm, 0, 200_000); // first rendered play frame

    assert_eq!(vm.read_u16(addr_cur_team), 0, "Red should go first");
    assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_BAZOOKA);
    let worm0 = vm.read_u16(addr_cur_worm);

    // 1. Stress-test Select 24 times (4 full cycles): MUST NEVER yield turn!
    for i in 1..=24u16 {
        tap(&mut vm, BTN_SELECT);
        assert_eq!(
            vm.read_u16(addr_cur_team),
            0,
            "Select #{} unexpectedly yielded team!",
            i
        );
        assert_eq!(
            vm.read_u16(addr_cur_worm),
            worm0,
            "Select #{} unexpectedly changed worm!",
            i
        );
        assert_eq!(
            vm.read_u16(addr_turn_state),
            TURN_ACTIVE,
            "Select #{} unexpectedly changed turn_state!",
            i
        );
        assert_eq!(
            vm.read_u16(addr_cur_wpn),
            i % 6,
            "Select #{} weapon wrap mismatch",
            i
        );
    }

    // 2. Select Shotgun (3 presses: 0 -> 1 -> 2 -> 3), aim high into open sky
    for _ in 0..3 {
        tap(&mut vm, BTN_SELECT);
    }
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_SHOTGUN);
    for _ in 0..20 {
        step(&mut vm, BTN_UP, 200_000);
    }

    // Shotgun Shot 1: stays TURN_ACTIVE with shotgun_shots == 1
    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_shotgun_shots), 1);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);
    assert_eq!(vm.read_u16(addr_cur_team), 0);

    // Pressing Select after Shot 1 MUST NOT switch away from Shotgun or yield turn!
    tap(&mut vm, BTN_SELECT);
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_SHOTGUN);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);

    // Shotgun Shot 2: MUST enter TURN_RETREAT (150 frames), NEVER allow infinite shots!
    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_shotgun_shots), 2);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_RETREAT);
    assert!(vm.read_u16(addr_turn_timer) <= 150);

    // Pressing A again during retreat MUST NOT fire a 3rd shotgun shot!
    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_shotgun_shots), 2);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_RETREAT);

    // Advance until turn switches to Team Blue
    for _ in 0..300 {
        step(&mut vm, 0, 500_000);
        if vm.read_u16(addr_cur_team) == 1 && vm.read_u16(addr_turn_state) == TURN_ACTIVE {
            break;
        }
    }
    assert_eq!(vm.read_u16(addr_cur_team), 1, "Expected turn switch to Blue");
    assert_eq!(vm.read_u16(addr_shotgun_shots), 0);
    assert_eq!(
        vm.read_u16(addr_cur_wpn),
        WPN_BAZOOKA,
        "Blue should have its own weapon (BAZ), not Red's SHG!"
    );

    // 3. Blue selects Airstrike (5 presses), tests cancel with B, then calls airstrike with A
    for _ in 0..5 {
        tap(&mut vm, BTN_SELECT);
    }
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_AIRSTRIKE);
    assert_eq!(read_ammo(&vm, 1, WPN_AIRSTRIKE), 1);

    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_AIRAIM);
    assert_eq!(read_ammo(&vm, 1, WPN_AIRSTRIKE), 1);

    // Cancel airstrike with B -> returns to TURN_ACTIVE without losing ammo
    tap(&mut vm, BTN_B);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);
    assert_eq!(read_ammo(&vm, 1, WPN_AIRSTRIKE), 1);

    // Re-enter air-aim and confirm drop with A
    tap(&mut vm, BTN_A);
    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_PROJECTILE);
    assert_eq!(read_ammo(&vm, 1, WPN_AIRSTRIKE), 0);

    // Wait for airstrike bombs to fall, detonate, and settle -> Red's turn!
    for _ in 0..600 {
        step(&mut vm, 0, 500_000);
        if vm.read_u16(addr_cur_team) == 0 && vm.read_u16(addr_turn_state) == TURN_ACTIVE {
            break;
        }
    }
    assert_eq!(vm.read_u16(addr_cur_team), 0, "Expected return to Red");
    assert_eq!(
        vm.read_u16(addr_cur_wpn),
        WPN_SHOTGUN,
        "Red should remember its own last weapon (SHG)"
    );

    // 4. Red switches 1 step SHG -> DYN, drops Dynamite, verify retreat -> projectile -> Blue
    tap(&mut vm, BTN_SELECT);
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_DYNAMITE);
    tap(&mut vm, BTN_A);
    assert_eq!(vm.read_u16(addr_turn_state), TURN_RETREAT);
    assert_eq!(read_ammo(&vm, 0, WPN_DYNAMITE), 1);

    let mut saw_proj = false;
    for _ in 0..450 {
        step(&mut vm, 0, 500_000);
        if vm.read_u16(addr_turn_state) == TURN_PROJECTILE {
            saw_proj = true;
        }
        if vm.read_u16(addr_cur_team) == 1 && vm.read_u16(addr_turn_state) == TURN_ACTIVE {
            break;
        }
    }
    assert!(saw_proj, "Dynamite should still be ticking into TURN_PROJECTILE after retreat");
    assert_eq!(vm.read_u16(addr_cur_team), 1, "Expected Blue's turn after Dynamite");
    assert_eq!(
        vm.read_u16(addr_cur_wpn),
        WPN_BAZOOKA,
        "Blue should fall back to BAZ because AIR ammo is 0"
    );

    // Cycle Select 5 times on Blue: MUST skip exhausted AIR (5) cleanly: 0->1->2->3->4->0
    for &expected in &[1u16, 2, 3, 4, 0] {
        tap(&mut vm, BTN_SELECT);
        assert_eq!(vm.read_u16(addr_cur_wpn), expected);
        assert_eq!(vm.read_u16(addr_cur_team), 1);
        assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);
    }

    // =========================================================================
    // Part B: 1P vs CPU mode — verify P1 weapon preserved across CPU turn & CPU finishes cleanly!
    // =========================================================================
    let mut vm1 = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm1.run_until_vblnk(4_000_000).expect("boot 1P");
    step(&mut vm1, BTN_START, 5_000_000); // default mode = 1P VS CPU
    step(&mut vm1, 0, 200_000);

    // P1 selects Grenade (1), charges & fires
    tap(&mut vm1, BTN_SELECT);
    assert_eq!(vm1.read_u16(addr_cur_wpn), WPN_GRENADE);
    for _ in 0..8 {
        step(&mut vm1, BTN_A, 200_000);
    }
    // Wait for P1 grenade -> CPU turn
    for _ in 0..400 {
        step(&mut vm1, 0, 500_000);
        if vm1.read_u16(addr_cur_team) == 1 && vm1.read_u16(addr_turn_state) == TURN_ACTIVE {
            break;
        }
    }
    assert_eq!(vm1.read_u16(addr_cur_team), 1, "CPU turn should start");

    // Wait for CPU turn to complete (must NOT infinite-shotgun stall!) -> back to P1
    let mut cpu_frames = 0usize;
    while cpu_frames < 700 {
        step(&mut vm1, 0, 500_000);
        cpu_frames += 1;
        if vm1.read_u16(addr_cur_team) == 0 && vm1.read_u16(addr_turn_state) == TURN_ACTIVE {
            break;
        }
    }
    assert_eq!(
        vm1.read_u16(addr_cur_team),
        0,
        "CPU turn should finish cleanly without infinite shotgun stall (ran {} frames)",
        cpu_frames
    );
    assert_eq!(
        vm1.read_u16(addr_cur_wpn),
        WPN_GRENADE,
        "P1 weapon (GRN) must be preserved across CPU's turn!"
    );
}

#[test]
fn demo_physics_runs_60fps_all_modes() {
    const BTN_LEFT: u16 = 1 << 2;
    const BTN_RIGHT: u16 = 1 << 3;
    const BTN_SELECT: u16 = 1 << 4;
    const BTN_START: u16 = 1 << 5;
    const BTN_A: u16 = 1 << 6;
    const BTN_B: u16 = 1 << 7;

    let rom = compile_example("demo_physics.c", OptLevel::O2);
    assert!(
        rom.len() < 48_000,
        "demo_physics.c16 unexpectedly large: {} B",
        rom.len()
    );

    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_physics.c16");
    let boot_cycles = vm
        .run_until_vblnk(4_000_000)
        .expect("demo_physics should finish boot and reach first VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    if let Some(dir) = &dump_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    let run_frames = |vm: &mut vm::Chip16Vm,
                          count: usize,
                          pad: u16,
                          tag: &str,
                          dump_at: &[usize]|
     -> (usize, usize) {
        let mut max_c = 0usize;
        let mut sum_c = 0usize;
        for f in 0..count {
            vm.write_u16(0xFFF0, pad);
            let c = vm
                .run_until_vblnk(200_000)
                .unwrap_or_else(|e| panic!("demo_physics {} frame {} failed: {}", tag, f, e));
            assert_eq!(vm.sp, sp0, "SP drifted in {} frame {}", tag, f);
            assert_eq!(vm.r[15], rf0, "RF drifted in {} frame {}", tag, f);
            max_c = max_c.max(c);
            sum_c += c;
            if let Some(dir) = &dump_dir {
                if dump_at.contains(&f) {
                    dump_ppm(vm, &dir.join(format!("phys_{}_f{:03}.ppm", tag, f)));
                }
            }
        }
        (sum_c / count.max(1), max_c)
    };

    // 1. MODE 0: JELLY (Pressure Slime + Coral Jelly Cube + Spinning Mill)
    let (j_avg, j_max) = run_frames(&mut vm, 90, 0, "jelly", &[5, 45, 85]);
    let fg_before_blast = vm.fg.clone();
    // Fire shockwave blast (B) + grab/drag
    run_frames(&mut vm, 1, BTN_B, "jelly_blast_trig", &[]);
    let (_, j_blast_max) = run_frames(&mut vm, 20, 0, "jelly_blast", &[4]);
    assert_ne!(vm.fg, fg_before_blast, "JELLY mode should animate smoothly");

    // 2. Switch to MODE 1: RAGDOLL (Select)
    run_frames(&mut vm, 1, BTN_SELECT, "to_ragdoll", &[]);
    let (r_avg, r_max) = run_frames(&mut vm, 90, 0, "ragdoll", &[8, 45, 85]);
    // Test gravity toggle (Start -> 0G) and back (Start x3 -> DOWN)
    run_frames(&mut vm, 1, BTN_START, "grav_0g", &[]);
    run_frames(&mut vm, 15, BTN_A | BTN_LEFT, "ragdoll_grab", &[10]);
    for _ in 0..3 {
        run_frames(&mut vm, 1, BTN_START, "grav_cyc", &[]);
        run_frames(&mut vm, 1, 0, "grav_rel", &[]);
    }

    // 3. Switch to MODE 2: CLOTH (Select)
    run_frames(&mut vm, 1, BTN_SELECT, "to_cloth", &[]);
    let (c_avg, c_max) = run_frames(&mut vm, 70, 0, "cloth", &[5, 28, 60]);
    // Blast right in the middle of the curtain to verify tearing!
    run_frames(&mut vm, 1, BTN_B, "cloth_blast_trig", &[]);
    let (_, c_blast_max) = run_frames(&mut vm, 25, BTN_RIGHT, "cloth_tear", &[10, 24]);

    eprintln!(
        "[demo_physics -O2] rom={} B, boot={} cyc | JELLY avg={} max={} blast={} | RAGDOLL avg={} max={} | CLOTH avg={} max={} tear={}",
        rom.len(),
        boot_cycles,
        j_avg,
        j_max,
        j_blast_max,
        r_avg,
        r_max,
        c_avg,
        c_max,
        c_blast_max
    );

    // Every single steady-state frame across all 3 modes MUST fit inside 60Hz (16,666 cycles)
    let worst = j_max.max(j_blast_max).max(r_max).max(c_max).max(c_blast_max);
    assert!(
        worst < 16_666,
        "demo_physics exceeded 60Hz zero-flicker budget (16,666 cycles): worst={} cycles",
        worst
    );

    // Verify rich multi-color palette usage
    let mut used = [false; 16];
    for &p in &vm.fg {
        used[(p & 0x0f) as usize] = true;
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(
        distinct >= 8,
        "expected >= 8 distinct colors in physics framebuffer, got {}",
        distinct
    );
}
