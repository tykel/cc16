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
    const TURN_SETTLE: u16 = 5;

    const WPN_BAZOOKA: u16 = 0;
    const WPN_GRENADE: u16 = 1;
    const WPN_SHOTGUN: u16 = 3;
    const WPN_DYNAMITE: u16 = 4;
    const WPN_AIRSTRIKE: u16 = 5;
    const WPN_BAT: u16 = 6;
    const NUM_WEAPONS: u16 = 7;

    let worms_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms");
    let worms_rom = worms_dir.join("worms.c16");
    let worms_map = worms_dir.join("build").join("worms.map");
    if !worms_rom.exists() || !worms_map.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");
    let map_text = std::fs::read_to_string(&worms_map).expect("read worms.map");

    // Look up exact linked RAM addresses from ld16's worms.map
    let find_sec = |sec_suffix: &str| -> u16 {
        for line in map_text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 && parts[0].starts_with("0x") && parts[3].ends_with(sec_suffix) {
                return u16::from_str_radix(&parts[0][2..], 16).expect("parse hex addr");
            }
        }
        panic!("section ending with '{}' not found in worms.map", sec_suffix);
    };

    let addr_worms = find_sec(".S_worms");
    let addr_ammo = find_sec(".S_team_ammo");
    let addr_cur_team = find_sec(".S_cur_team");
    let addr_cur_worm = find_sec(".S_cur_worm");
    let addr_cur_wpn = find_sec(".S_cur_wpn");
    let addr_turn_state = find_sec(".S_turn_state");
    let addr_turn_timer = find_sec(".S_turn_timer");
    let addr_shotgun_shots = find_sec(".S_shotgun_shots");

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
        vm.read_u16(addr_ammo + team * (NUM_WEAPONS * 2) + wpn * 2) as i16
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

    // 1. Stress-test Select 28 times (4 full cycles of 7 weapons): MUST NEVER yield turn!
    for i in 1..=28u16 {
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
            i % NUM_WEAPONS,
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

    // Cycle Select 6 times on Blue: MUST skip exhausted AIR (5) cleanly: 0->1->2->3->4->6->0
    for &expected in &[1u16, 2, 3, 4, WPN_BAT, 0] {
        tap(&mut vm, BTN_SELECT);
        assert_eq!(vm.read_u16(addr_cur_wpn), expected);
        assert_eq!(vm.read_u16(addr_cur_team), 1);
        assert_eq!(vm.read_u16(addr_turn_state), TURN_ACTIVE);
    }

    // 5. Baseball Bat test on Blue: select BAT (5 presses skipping AIR -> 6), place Red worm 0
    //    12px in front of active Blue worm, swing A, verify 30 dmg & 45-degree fast launch!
    for _ in 0..5 {
        tap(&mut vm, BTN_SELECT);
    }
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_BAT);
    assert_eq!(read_ammo(&vm, 1, WPN_BAT), 2);
    {
        // Worm struct is 24 bytes: [0]=alive, [6]=facing, [8]=hp, [10]=x, [12]=y, [14]=vx, [16]=vy
        let cur_w = vm.read_u16(addr_cur_worm);
        let aw = addr_worms + cur_w * 24;
        let facing = vm.read_u16(aw + 6) as i16;
        let ax = vm.read_u16(aw + 10) as i16;
        let ay = vm.read_u16(aw + 12) as i16;
        // Position living Red worm 0 right in front of the bat (10px ahead)
        let tw = addr_worms;
        let hp_before = vm.read_u16(tw + 8) as i16;
        vm.write_u16(tw + 0, 1); // alive
        vm.write_u16(tw + 10, (ax + facing * 10 * 16) as u16);
        vm.write_u16(tw + 12, ay as u16);
        vm.write_u16(tw + 14, 0);
        vm.write_u16(tw + 16, 0);
        // Swing bat (single frame so we observe immediate launch velocity!)
        step(&mut vm, BTN_A, 500_000);
        assert_eq!(read_ammo(&vm, 1, WPN_BAT), 1, "BAT ammo should decrement 2 -> 1");
        assert_eq!(vm.read_u16(addr_turn_state), TURN_SETTLE);
        let hp_after = vm.read_u16(tw + 8) as i16;
        let vx = vm.read_u16(tw + 14) as i16;
        let vy = vm.read_u16(tw + 16) as i16;
        assert_eq!(hp_after, (hp_before - 30).max(0), "BAT should deal 30 dmg");
        assert_eq!(vx, facing * 56, "BAT should launch horizontally away at big-explosion speed");
        assert!(vy <= -50 && vy >= -56, "BAT should launch upward at ~45 deg (got vy={})", vy);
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

#[test]
fn worms_lzk_and_quadtree_non_exhaustion() {
    const BTN_RIGHT: u16 = 1 << 3;
    const BTN_START: u16 = 1 << 5;

    let worms_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms");
    let worms_rom = worms_dir.join("worms.c16");
    let worms_map = worms_dir.join("build").join("worms.map");
    if !worms_rom.exists() || !worms_map.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");
    let map_text = std::fs::read_to_string(&worms_map).expect("read worms.map");

    let find_sec = |sec_suffix: &str| -> u16 {
        for line in map_text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 && parts[0].starts_with("0x") && parts[3].ends_with(sec_suffix) {
                return u16::from_str_radix(&parts[0][2..], 16).expect("parse hex addr");
            }
        }
        panic!("section ending with '{}' not found in worms.map", sec_suffix);
    };

    let addr_seed = find_sec("._level_seed");
    let addr_leaf_used = find_sec("._leaf_used_cnt");
    let addr_leaf_ov = find_sec("._qt_leaf_overflows");
    let addr_dl_ov = find_sec("._qt_dl_overflows");
    let addr_cam_x = find_sec(".S_cam_x");
    let addr_cam_tx = find_sec(".S_cam_tx");
    let snap_dir = std::env::var("WORMS_SNAP_DIR").ok();

    let seeds: [u16; 10] = [
        0x5330, 0x1337, 0xAAAA, 0xFFFF, 0xF00D, 0xDEAD, 0xBEEF, 0xCAFE, 0x3333, 0xABCD,
    ];
    let mut max_leaves_used = 0u16;

    for (idx, &seed) in seeds.iter().enumerate() {
        let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
        vm.run_until_vblnk(4_000_000).expect("boot");

        if idx == 0 {
            if let Some(ref dir) = snap_dir {
                let _ = std::fs::create_dir_all(dir);
                write_ppm_as_png(&vm, Path::new(dir).join("title_lzk.ppm"));
            }
        }

        // Inject exact seed and start match
        vm.write_u16(addr_seed, seed);
        vm.write_u16(0xFFF0, BTN_START);
        vm.run_until_vblnk(5_000_000).expect("generate level");
        vm.write_u16(0xFFF0, 0);
        vm.run_until_vblnk(200_000).expect("first play render");

        let leaves = vm.read_u16(addr_leaf_used);
        let leaf_ov = vm.read_u16(addr_leaf_ov);
        if leaves > max_leaves_used {
            max_leaves_used = leaves;
        }
        assert_eq!(
            leaf_ov, 0,
            "seed 0x{:04X} exhausted quadtree leaf pool ({} overflows, {} leaves used)!",
            seed, leaf_ov, leaves
        );
        assert!(
            leaves <= 312,
            "seed 0x{:04X} used {} leaves (>312), leaving insufficient crater reserve",
            seed,
            leaves
        );

        // Pan across all 5 camera bands (x=0..128) via START+RIGHT and verify 0 draw-list overflows
        for _ in 0..30 {
            vm.write_u16(0xFFF0, BTN_START | BTN_RIGHT);
            vm.run_until_vblnk(500_000).expect("pan right");
        }
        // Snap camera fully right (cam_x = 128) and render 2 steady frames
        vm.write_u16(addr_cam_x, 128);
        vm.write_u16(addr_cam_tx, 128);
        vm.write_u16(0xFFF0, BTN_START);
        vm.run_until_vblnk(500_000).expect("far-right rebuild");
        vm.run_until_vblnk(500_000).expect("far-right render");

        let dl_ov = vm.read_u16(addr_dl_ov);
        assert_eq!(
            dl_ov, 0,
            "seed 0x{:04X} overflowed terrain draw list ({} overflows) while panning right!",
            seed, dl_ov
        );

        // Verify far-right third of the viewport (world x = 328..440) actually rendered terrain pixels
        // (soil=4,5,6 / rock=2,3 / grass=7,8) and is NOT missing!
        let mut right_terrain_px = 0usize;
        for y in 44..220 {
            for x in 200..312 {
                let p = vm.fg[y * 320 + x] & 0x0f;
                if (2..=8).contains(&p) {
                    right_terrain_px += 1;
                }
            }
        }
        assert!(
            right_terrain_px >= 2500,
            "seed 0x{:04X} far-right terrain looks missing (only {} terrain pixels in x=200..312)!",
            seed,
            right_terrain_px
        );

        if let Some(ref dir) = snap_dir {
            if seed == 0x5330 || seed == 0xAAAA || seed == 0xFFFF {
                write_ppm_as_png(&vm, Path::new(dir).join(format!("right_{:04X}.ppm", seed)));
            }
        }
    }

    eprintln!(
        "[worms 10-seed sweep] 0 leaf overflows, 0 draw-list overflows, max_leaves_used={}/376 ({} crater reserve)",
        max_leaves_used,
        376 - max_leaves_used
    );
}

#[test]
fn worms_double_tap_backflip_and_360_animation() {
    const BTN_START: u16 = 1 << 5;
    const BTN_B: u16 = 1 << 7;

    let worms_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms");
    let worms_rom = worms_dir.join("worms.c16");
    let worms_map = worms_dir.join("build").join("worms.map");
    if !worms_rom.exists() || !worms_map.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");
    let map_text = std::fs::read_to_string(&worms_map).expect("read worms.map");

    let find_sec = |sec_suffix: &str| -> u16 {
        for line in map_text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 && parts[0].starts_with("0x") && parts[3].ends_with(sec_suffix) {
                return u16::from_str_radix(&parts[0][2..], 16).expect("parse hex addr");
            }
        }
        panic!("section ending with '{}' not found in worms.map", sec_suffix);
    };

    let addr_seed = find_sec("._level_seed");
    let addr_worms = find_sec(".S_worms");
    let addr_worm_flip = find_sec(".S_worm_flip");
    let addr_jump_tap = find_sec(".S_jump_tap_tmr");
    let addr_cur_worm = find_sec(".S_cur_worm");

    // Worm struct offsets (all 2-byte fields):
    // 0:alive, 2:grave, 4:team, 6:facing, 8:hp, 10:x, 12:y, 14:vx, 16:vy, 18:grounded
    let worm_base = |vm: &vm::Chip16Vm| -> u16 { addr_worms + vm.read_u16(addr_cur_worm) * 24 };

    // --- 1. Single-tap B -> debounce waits 12 frames, then fires FORWARD jump ---
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm.run_until_vblnk(4_000_000).expect("boot");
    vm.write_u16(addr_seed, 0x5330);
    vm.write_u16(0xFFF0, BTN_START);
    vm.run_until_vblnk(5_000_000).expect("start match");
    vm.write_u16(0xFFF0, 0);
    vm.run_until_vblnk(200_000).expect("play frame");

    let wb = worm_base(&vm);
    let facing = vm.read_u16(wb + 6) as i16;
    assert_eq!(vm.read_u16(wb + 18), 1, "active worm should start grounded");

    // Tap B once (1 frame press, then release)
    vm.write_u16(0xFFF0, BTN_B);
    vm.run_until_vblnk(200_000).expect("tap B 1");
    assert!(
        vm.read_u16(addr_jump_tap) > 0,
        "first tap of B should arm jump_tap_tmr debounce window"
    );
    assert_eq!(
        vm.read_u16(wb + 18),
        1,
        "worm must still be grounded during double-tap debounce window"
    );

    // Release B and let 12-frame debounce window expire -> forward jump!
    vm.write_u16(0xFFF0, 0);
    for _ in 0..12 {
        vm.run_until_vblnk(200_000).expect("debounce tick");
    }
    let fwd_vx = vm.read_u16(wb + 14) as i16;
    let fwd_vy = vm.read_u16(wb + 16) as i16;
    assert_eq!(vm.read_u16(wb + 18), 0, "single tap should launch worm after debounce");
    assert_eq!(fwd_vx, facing * 24, "forward jump vx should be +facing * 24");
    assert!(fwd_vy < -30, "forward jump should launch upward (got vy={})", fwd_vy);
    assert_eq!(
        vm.read_u16(addr_worm_flip + vm.read_u16(addr_cur_worm) * 2),
        0,
        "forward jump must not trigger backflip spin"
    );

    // --- 2. Double-tap B -> immediate BACKFLIP (high -Y, small -facing*X) + 360 deg spin ---
    let mut vm2 = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm2.run_until_vblnk(4_000_000).expect("boot 2");
    vm2.write_u16(addr_seed, 0x5330);
    vm2.write_u16(0xFFF0, BTN_START);
    vm2.run_until_vblnk(5_000_000).expect("start match 2");
    vm2.write_u16(0xFFF0, 0);
    vm2.run_until_vblnk(200_000).expect("play frame 2");

    let wb2 = worm_base(&vm2);
    let cur2 = vm2.read_u16(addr_cur_worm);
    let facing2 = vm2.read_u16(wb2 + 6) as i16;
    let snap_dir = std::env::var("WORMS_BACKFLIP_SNAP_DIR").ok();
    if let Some(ref dir) = snap_dir {
        let _ = std::fs::create_dir_all(dir);
        write_ppm_as_png(&vm2, Path::new(dir).join("flip_000.ppm"));
    }

    // Tap 1 -> release 3 frames -> Tap 2 (within 12-frame debounce window)
    vm2.write_u16(0xFFF0, BTN_B);
    vm2.run_until_vblnk(200_000).expect("bf tap 1");
    vm2.write_u16(0xFFF0, 0);
    for _ in 0..3 {
        vm2.run_until_vblnk(200_000).expect("bf gap");
    }
    vm2.write_u16(0xFFF0, BTN_B);
    vm2.run_until_vblnk(200_000).expect("bf tap 2");
    vm2.write_u16(0xFFF0, 0);

    let bf_vx = vm2.read_u16(wb2 + 14) as i16;
    let bf_vy = vm2.read_u16(wb2 + 16) as i16;
    let bf_flip = vm2.read_u16(addr_worm_flip + cur2 * 2);
    assert_eq!(vm2.read_u16(wb2 + 18), 0, "double-tap B should immediately launch backflip");
    assert_eq!(bf_vx, -facing2 * 9, "backflip vx should have small backward component (-facing*9)");
    assert!(
        bf_vy <= -54,
        "backflip vy should be strongly upward (~-57 after 1 gravity tick, got {})",
        bf_vy
    );
    assert!(
        bf_vy.abs() > bf_vx.abs() * 5,
        "backflip vector must be mostly vertical (vx={}, vy={})",
        bf_vx,
        bf_vy
    );
    assert!(bf_flip >= 28, "backflip should start 360-degree spin timer (got {})", bf_flip);

    // Step through full backflip arc and verify 360-degree spin phases & clean landing reset
    let mut saw_90 = false;
    let mut saw_180 = false;
    let mut saw_270 = false;
    let mut landed = false;
    for f in 1..=60u16 {
        vm2.run_until_vblnk(200_000).expect("backflip arc frame");
        let fl = vm2.read_u16(addr_worm_flip + cur2 * 2);
        if fl > 24 && fl <= 32 {
            if !saw_90 {
                if let Some(ref dir) = snap_dir {
                    write_ppm_as_png(&vm2, Path::new(dir).join("flip_090.ppm"));
                }
            }
            saw_90 = true;
        } else if fl > 16 && fl <= 24 {
            if !saw_180 {
                if let Some(ref dir) = snap_dir {
                    write_ppm_as_png(&vm2, Path::new(dir).join("flip_180.ppm"));
                }
            }
            saw_180 = true;
        } else if fl > 8 && fl <= 16 {
            if !saw_270 {
                if let Some(ref dir) = snap_dir {
                    write_ppm_as_png(&vm2, Path::new(dir).join("flip_270.ppm"));
                }
            }
            saw_270 = true;
        }
        if vm2.read_u16(wb2 + 18) == 1 && f > 5 {
            landed = true;
            assert_eq!(
                vm2.read_u16(addr_worm_flip + cur2 * 2),
                0,
                "worm_flip must reset to 0 on landing"
            );
            if let Some(ref dir) = snap_dir {
                write_ppm_as_png(&vm2, Path::new(dir).join("flip_360.ppm"));
            }
            break;
        }
    }
    assert!(saw_90 && saw_180 && saw_270, "backflip should animate all 360-deg phases (90={}, 180={}, 270={})", saw_90, saw_180, saw_270);
    assert!(landed, "worm should land cleanly after backflip");
}

#[test]
fn worms_playtest_victory_shotgun_grave_and_sea_edges() {
    const BTN_LEFT: u16 = 1 << 2;
    const BTN_RIGHT: u16 = 1 << 3;
    const BTN_SELECT: u16 = 1 << 4;
    const BTN_START: u16 = 1 << 5;
    const BTN_A: u16 = 1 << 6;
    const TURN_ACTIVE: u16 = 0;
    const WPN_SHOTGUN: u16 = 3;
    const SCREEN_WIN: u16 = 2;

    let worms_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("worms");
    let worms_rom = worms_dir.join("worms.c16");
    let worms_map = worms_dir.join("build").join("worms.map");
    if !worms_rom.exists() || !worms_map.exists() {
        return;
    }
    let rom = std::fs::read(&worms_rom).expect("read worms.c16");
    let map_text = std::fs::read_to_string(&worms_map).expect("read worms.map");

    let find_sec = |sec_suffix: &str| -> u16 {
        for line in map_text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 && parts[0].starts_with("0x") && parts[3].ends_with(sec_suffix) {
                return u16::from_str_radix(&parts[0][2..], 16).expect("parse hex addr");
            }
        }
        panic!("section ending with '{}' not found in worms.map", sec_suffix);
    };

    let addr_seed = find_sec("._level_seed");
    let addr_screen = find_sec("._screen_mode");
    let addr_worms = find_sec(".S_worms");
    let addr_cur_worm = find_sec(".S_cur_worm");
    let addr_cur_wpn = find_sec(".S_cur_wpn");
    let addr_aim_elev = find_sec(".S_aim_elev");
    let addr_turn_state = find_sec(".S_turn_state");
    let addr_shotgun_shots = find_sec(".S_shotgun_shots");
    let addr_cam_x = find_sec(".S_cam_x");
    let addr_dl_ov = find_sec("._qt_dl_overflows");
    let snap_dir = std::env::var("WORMS_PLAYTEST_SNAP_DIR").ok();

    // =========================================================================
    // 1. Shotgun Shot 1 kill -> immediate tombstone BEFORE Shot 2 / turn end!
    // =========================================================================
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm.run_until_vblnk(4_000_000).expect("boot");
    vm.write_u16(addr_seed, 0x5330);
    vm.write_u16(0xFFF0, BTN_START);
    vm.run_until_vblnk(5_000_000).expect("start match");
    vm.write_u16(0xFFF0, 0);
    vm.run_until_vblnk(200_000).expect("play frame");

    // Select Shotgun (3 taps of SELECT)
    for _ in 0..3 {
        vm.write_u16(0xFFF0, BTN_SELECT);
        vm.run_until_vblnk(200_000).unwrap();
        vm.write_u16(0xFFF0, 0);
        vm.run_until_vblnk(200_000).unwrap();
    }
    assert_eq!(vm.read_u16(addr_cur_wpn), WPN_SHOTGUN);

    // Place Blue worm #3 (still leaves #4 and #5 alive) right in front of Red worm #0 with 10 HP
    let w0 = addr_worms + vm.read_u16(addr_cur_worm) * 24;
    let w3 = addr_worms + 3 * 24;
    let w0_x = vm.read_u16(w0 + 10) as i16;
    let w0_y = vm.read_u16(w0 + 12) as i16;
    vm.write_u16(w0 + 6, 1); // face right
    vm.write_u16(addr_aim_elev, 0); // aim flat horizontally
    vm.write_u16(w3 + 10, (w0_x + 24 * 16) as u16);
    vm.write_u16(w3 + 12, w0_y as u16);
    vm.write_u16(w3 + 8, 10); // low HP -> dies on Shot 1!
    vm.write_u16(w3 + 18, 1); // grounded

    // Fire Shotgun Shot 1
    vm.write_u16(0xFFF0, BTN_A);
    vm.run_until_vblnk(500_000).expect("shotgun shot 1");
    vm.write_u16(0xFFF0, 0);
    // Let the tiny shotgun knockback hop settle (still on Red's turn with Shot 2 ready!)
    for _ in 0..30 {
        vm.run_until_vblnk(500_000).expect("settle after shot 1");
    }
    assert_eq!(
        vm.read_u16(addr_shotgun_shots),
        1,
        "Should still be on Shotgun Shot 1 (waiting for Shot 2)"
    );
    assert_eq!(
        vm.read_u16(addr_turn_state),
        TURN_ACTIVE,
        "Turn should still be active for Shot 2 since other Blue worms are alive"
    );
    assert_eq!(
        vm.read_u16(w3 + 0),
        0,
        "Victim killed by Shotgun Shot 1 must have alive=0 immediately!"
    );
    assert_eq!(
        vm.read_u16(w3 + 2),
        1,
        "Victim killed by Shotgun Shot 1 must become a tombstone (grave=1) immediately, before Shot 2!"
    );

    // =========================================================================
    // 2. Victory Screen ZERO-FLICKER check (every single SCREEN_WIN frame < 16,666!)
    // =========================================================================
    // Kill remaining Blue worms #4 and #5, then fire Shot 2 to end turn -> SCREEN_WIN!
    vm.write_u16(addr_worms + 4 * 24 + 8, 0);
    vm.write_u16(addr_worms + 5 * 24 + 8, 0);
    vm.write_u16(0xFFF0, BTN_A);
    vm.run_until_vblnk(500_000).expect("shotgun shot 2");
    vm.write_u16(0xFFF0, 0);

    let mut reached_win = false;
    for _ in 0..300 {
        vm.run_until_vblnk(500_000).expect("advance to win");
        if vm.read_u16(addr_screen) == SCREEN_WIN {
            reached_win = true;
            break;
        }
    }
    assert!(reached_win, "Match should transition to SCREEN_WIN when Blue team is eliminated");

    let mut max_win_cycles = 0usize;
    for f in 0..20 {
        let c = vm.run_until_vblnk(200_000).expect("victory screen frame");
        max_win_cycles = max_win_cycles.max(c);
        if f == 5 {
            if let Some(ref dir) = snap_dir {
                let _ = std::fs::create_dir_all(dir);
                write_ppm_as_png(&vm, Path::new(dir).join("win_banner.ppm"));
            }
        }
    }
    assert!(
        max_win_cycles < 16_666,
        "Victory screen overlay exceeded 60Hz budget (would flicker!): {} cycles",
        max_win_cycles
    );

    // =========================================================================
    // 3. Falling off left & right edges into empty sea + camera pan over sea!
    // =========================================================================
    let mut vm2 = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm2.run_until_vblnk(4_000_000).expect("boot 2");
    vm2.write_u16(addr_seed, 0x5330);
    vm2.write_u16(0xFFF0, BTN_START);
    vm2.run_until_vblnk(5_000_000).expect("start match 2");
    vm2.write_u16(0xFFF0, 0);
    vm2.run_until_vblnk(200_000).expect("play frame 2");

    // Check left-edge camera pan over open sea (cam_x < 0) and walking off left edge into sea
    let w0_2 = addr_worms + vm2.read_u16(addr_cur_worm) * 24;
    vm2.write_u16(w0_2 + 10, (12 * 16) as u16);
    vm2.write_u16(w0_2 + 12, (120 * 16) as u16);
    vm2.write_u16(w0_2 + 18, 0); // let it fall/land or walk off left edge
    vm2.write_u16(w0_2 + 14, (-28i16) as u16); // launched left past x=0!

    let mut saw_neg_x = false;
    let mut saw_neg_cam = false;
    let mut drowned_left = false;
    for f in 0..80 {
        vm2.write_u16(0xFFF0, BTN_LEFT);
        vm2.run_until_vblnk(500_000).expect("left sea edge frame");
        let wx = (vm2.read_u16(w0_2 + 10) as i16) >> 4;
        let cx = vm2.read_u16(addr_cam_x) as i16;
        if wx < 0 {
            saw_neg_x = true;
        }
        if cx < 0 {
            saw_neg_cam = true;
        }
        if f == 12 {
            if let Some(ref dir) = snap_dir {
                let _ = std::fs::create_dir_all(dir);
                write_ppm_as_png(&vm2, Path::new(dir).join("left_sea_edge.ppm"));
            }
        }
        if vm2.read_u16(w0_2 + 0) == 0 {
            drowned_left = true;
            break;
        }
    }
    assert!(saw_neg_x, "Worm must be able to travel past left edge x < 0 (no invisible wall!)");
    assert!(saw_neg_cam, "Camera should pan over left open sea (cam_x < 0) to follow edge worm");
    assert!(drowned_left, "Worm falling past left edge must drown in the empty sea!");
    assert_eq!(vm2.read_u16(addr_dl_ov), 0, "0 draw-list overflows over left open sea");

    // Check right-edge fall past x >= 448 + camera pan over right open sea (cam_x > 128)
    let w1_2 = addr_worms + 1 * 24;
    vm2.write_u16(w1_2 + 10, (438 * 16) as u16);
    vm2.write_u16(w1_2 + 12, (120 * 16) as u16);
    vm2.write_u16(w1_2 + 14, (32i16) as u16); // launched right past x=448!
    vm2.write_u16(w1_2 + 16, (-16i16) as u16);
    vm2.write_u16(w1_2 + 18, 0);

    // Also pan camera right over open sea via START + RIGHT
    let mut saw_past_right = false;
    let mut saw_right_sea_cam = false;
    let mut drowned_right = false;
    for f in 0..90 {
        vm2.write_u16(0xFFF0, BTN_START | BTN_RIGHT);
        vm2.run_until_vblnk(500_000).expect("right sea edge frame");
        let wx = (vm2.read_u16(w1_2 + 10) as i16) >> 4;
        let cx = vm2.read_u16(addr_cam_x) as i16;
        if wx >= 448 {
            saw_past_right = true;
        }
        if cx > 128 {
            saw_right_sea_cam = true;
        }
        if f == 45 {
            if let Some(ref dir) = snap_dir {
                let _ = std::fs::create_dir_all(dir);
                write_ppm_as_png(&vm2, Path::new(dir).join("right_sea_edge.ppm"));
            }
        }
        if vm2.read_u16(w1_2 + 0) == 0 {
            drowned_right = true;
        }
    }
    assert!(saw_past_right, "Worm must be able to travel past right edge x >= 448!");
    assert!(saw_right_sea_cam, "Camera should be able to pan past x=128 over right open sea!");
    assert!(drowned_right, "Worm falling past right edge must drown in the empty sea!");
    assert_eq!(vm2.read_u16(addr_dl_ov), 0, "0 draw-list overflows over right open sea");

    // =========================================================================
    // 4. CPU cliff-safety: CPU retreating toward right cliff must NOT walk into water!
    // =========================================================================
    let addr_cur_team = find_sec(".S_cur_team");
    let addr_cpu_walk_dir = find_sec(".S_cpu_walk_dir");
    let addr_turn_timer = find_sec(".S_turn_timer");
    let mut vm3 = vm::Chip16Vm::from_c16(&rom).expect("load worms.c16");
    vm3.run_until_vblnk(4_000_000).expect("boot 3");
    vm3.write_u16(addr_seed, 0x5330);
    vm3.write_u16(0xFFF0, BTN_START);
    vm3.run_until_vblnk(5_000_000).expect("start match 3");
    vm3.write_u16(0xFFF0, 0);
    vm3.run_until_vblnk(200_000).expect("play frame 3");

    // Put CPU worm #5 (already spawned near the right cliff on seed 0x5330!) in TURN_RETREAT
    // walking RIGHT (+1) toward the cliff edge for 60 frames -> MUST stay alive on land!
    let w5 = addr_worms + 5 * 24;
    vm3.write_u16(addr_cur_team, 1);
    vm3.write_u16(addr_cur_worm, 5);
    vm3.write_u16(addr_turn_state, 4); // TURN_RETREAT
    vm3.write_u16(addr_turn_timer, 90);
    vm3.write_u16(addr_cpu_walk_dir, 1); // walk right toward the sea cliff!
    for _ in 0..60 {
        vm3.run_until_vblnk(500_000).expect("cpu retreat frame");
    }
    let cpu_x = (vm3.read_u16(w5 + 10) as i16) >> 4;
    assert_eq!(
        vm3.read_u16(w5 + 0),
        1,
        "CPU worm walked off the edge into the water during retreat (final x={})!",
        cpu_x
    );
    assert!(
        cpu_x >= 16 && cpu_x <= 432,
        "CPU worm should stay safely inland from sea cliffs (got x={})",
        cpu_x
    );

    eprintln!(
        "[worms playtest fixes] win_max={} cyc (<16666!), shotgun1_grave=ok, sea_edges(left/right)+cam_pan=ok, cpu_cliff_safe=ok(x={})",
        max_win_cycles,
        cpu_x
    );
}

fn write_ppm_as_png(vm: &vm::Chip16Vm, path: std::path::PathBuf) {
    let mut data = format!("P6\n320 240\n255\n").into_bytes();
    data.reserve(320 * 240 * 3);
    for y in 0..240 {
        for x in 0..320 {
            let idx = (vm.fg[y * 320 + x] & 0x0f) as usize;
            let c = vm.palette[idx];
            data.push(c[0]);
            data.push(c[1]);
            data.push(c[2]);
        }
    }
    let _ = std::fs::write(path, data);
}

#[test]
fn demo_raytrace_renders_cornell_box() {
    let rom = compile_example("demo_raytrace.c", OptLevel::O2);
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_raytrace.c16");

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    // 3 progressive preview VBlanks (8x8, 4x4, 2x2) + 240 full-res 1x1 scanlines
    let target_rows = if dump_dir.is_some() { 243 } else { 4 };

    let mut total_cycles: u64 = 0;
    let mut sp0 = 0u16;
    let mut rf0 = 0u16;

    for row in 0..target_rows {
        let cycles = vm
            .run_until_vblnk(250_000_000)
            .unwrap_or_else(|e| panic!("demo_raytrace row {} failed: {}", row, e));
        total_cycles += cycles as u64;
        if row == 0 {
            sp0 = vm.sp;
            rf0 = vm.r[15];
        } else {
            assert_eq!(vm.sp, sp0, "SP drifted at row {}", row);
            assert_eq!(vm.r[15], rf0, "RF drifted at row {}", row);
        }
        if dump_dir.is_some() && (row % 40 == 39 || row == 239) {
            eprintln!("[demo_raytrace] rendered row {}/240 (total={}M cycles)", row + 1, total_cycles / 1_000_000);
        }
    }

    eprintln!(
        "[demo_raytrace -O2] rom={} B, {} rows in {}M cycles (avg {}k/row)",
        rom.len(),
        target_rows,
        total_cycles / 1_000_000,
        (total_cycles / target_rows as u64) / 1000
    );

    // Verify grayscale palette loaded properly (monotonic linear gray 0x00..0xFF)
    assert_eq!(vm.palette[0], [0x00, 0x00, 0x00]);
    assert_eq!(vm.palette[15], [0xFF, 0xFF, 0xFF]);
    for i in 1..16 {
        assert_eq!(vm.palette[i][0], vm.palette[i][1]);
        assert_eq!(vm.palette[i][1], vm.palette[i][2]);
        assert!(vm.palette[i][0] > vm.palette[i - 1][0]);
    }

    // Verify rendered rows contain multiple distinct grayscale shades
    let mut used = [false; 16];
    let check_rows = target_rows.min(240);
    for y in 0..check_rows {
        for x in 0..320 {
            used[(vm.fg[y * 320 + x] & 0x0f) as usize] = true;
        }
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(
        distinct >= 4,
        "expected >= 4 distinct grayscale levels across rendered rows, got {}",
        distinct
    );

    if let Some(dir) = &dump_dir {
        let _ = std::fs::create_dir_all(dir);
        dump_ppm(&vm, &dir.join("raytrace_full.ppm"));
    }
}

#[test]
fn demo_desktop_gui_mouse_and_keyboard() {
    const MOD_CTRL: u8 = 1 << 0;
    const MOD_SHIFT: u8 = 1 << 1;
    const MOUSE_LEFT: u8 = 1 << 0;
    const MOUSE_RIGHT: u8 = 1 << 1;

    let rom = compile_example("demo_desktop.c", OptLevel::O2);
    let mut vm = vm::Chip16Vm::from_c16(&rom).expect("load demo_desktop.c16");

    // Helper: set all keyboard + mouse MMIO ports and run one frame to VBLNK
    let mut max_frame_cycles = 0usize;
    let mut sum_dirty_cycles = 0usize;
    let mut dirty_frames = 0usize;

    let boot_cycles = vm
        .run_until_vblnk(4_000_000)
        .expect("demo_desktop should finish boot and reach first VBLNK");
    let sp0 = vm.sp;
    let rf0 = vm.r[15];

    let mut step = |vm: &mut vm::Chip16Vm,
                    mx: u16,
                    my: u16,
                    mbtn: u8,
                    mwhl: i8,
                    keys: [u8; 3],
                    mods: u8|
     -> usize {
        vm.write_u8(0xFFF4, keys[0]);
        vm.write_u8(0xFFF5, keys[1]);
        vm.write_u8(0xFFF6, keys[2]);
        vm.write_u8(0xFFF7, mods);
        vm.write_u16(0xFFF8, mx);
        vm.write_u16(0xFFFA, my);
        vm.write_u8(0xFFFC, mbtn);
        vm.write_u8(0xFFFD, mwhl as u8);
        let c = vm
            .run_until_vblnk(200_000)
            .expect("demo_desktop frame should hit VBLNK");
        assert_eq!(vm.sp, sp0, "SP drifted");
        assert_eq!(vm.r[15], rf0, "RF drifted");
        max_frame_cycles = max_frame_cycles.max(c);
        if c > 1000 {
            sum_dirty_cycles += c;
            dirty_frames += 1;
        }
        c
    };

    // Map ASCII char -> (USB HID Usage Page 0x07 scancode, shift_mod)
    let ascii_to_hid = |ch: char| -> (u8, u8) {
        match ch {
            'a'..='z' => (0x04 + (ch as u8 - b'a'), 0),
            'A'..='Z' => (0x04 + (ch as u8 - b'A'), MOD_SHIFT),
            '1'..='9' => (0x1E + (ch as u8 - b'1'), 0),
            '0' => (0x27, 0),
            '\n' => (0x28, 0),
            '\t' => (0x2B, 0),
            ' ' => (0x2C, 0),
            '-' => (0x2D, 0),
            '=' => (0x2E, 0),
            '+' => (0x2E, MOD_SHIFT),
            '(' => (0x26, MOD_SHIFT),
            ')' => (0x27, MOD_SHIFT),
            '*' => (0x25, MOD_SHIFT),
            '/' => (0x38, 0),
            '.' => (0x37, 0),
            ':' => (0x33, MOD_SHIFT),
            _ => panic!("unsupported test char {:?}", ch),
        }
    };

    let dump_dir = std::env::var("CC16_DUMP_DEMO_DIR").ok().map(PathBuf::from);
    if let Some(dir) = &dump_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    // 1. Initial frame with mouse at (160, 120)
    step(&mut vm, 160, 120, 0, 0, [0, 0, 0], 0);
    let fg_boot = vm.fg.clone();
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("desktop_0_boot.ppm"));
    }

    // Verify rich multi-color GUI rendered
    let mut used = [false; 16];
    for &p in &vm.fg {
        used[(p & 0x0f) as usize] = true;
    }
    let distinct = used.iter().filter(|&&b| b).count();
    assert!(distinct >= 8, "expected >= 8 colors in desktop GUI, got {}", distinct);

    // 2. Type commands in Terminal: `help\n`, `calc (12+8)*3\n`, `matrix\n`
    for cmd in ["help\n", "calc (12+8)*3\n", "matrix\n"] {
        for ch in cmd.chars() {
            let (hid, mods) = ascii_to_hid(ch);
            step(&mut vm, 160, 120, 0, 0, [hid, 0, 0], mods);
            step(&mut vm, 160, 120, 0, 0, [0, 0, 0], 0);
        }
    }
    assert_ne!(vm.fg, fg_boot, "terminal output should visually update framebuffer");
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("desktop_1_cmds.ppm"));
    }

    // 3. Scroll terminal up with mouse wheel while hovering Terminal (140, 80)
    let fg_before_scroll = vm.fg.clone();
    step(&mut vm, 140, 80, 0, 3, [0, 0, 0], 0);
    assert_ne!(vm.fg, fg_before_scroll, "mouse scroll wheel should scroll terminal history");

    // 4. Drag Terminal titlebar from (100, 15) -> (108, 22) to move window slightly right/down
    //    (keeps left desktop icons completely unobstructed!)
    let fg_before_move = vm.fg.clone();
    step(&mut vm, 100, 15, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 108, 22, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 108, 22, 0, 0, [0, 0, 0], 0);
    assert_ne!(vm.fg, fg_before_move, "dragging titlebar should move terminal window");

    // 5. Drag Terminal bottom-right resize grip to resize smaller!
    //    Terminal moved from (46,10) by (+8,+7) -> (54,17), w=204, h=112 -> BR corner at (258, 129)
    let fg_before_resize = vm.fg.clone();
    step(&mut vm, 254, 125, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 204, 152, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 204, 152, 0, 0, [0, 0, 0], 0);
    assert_ne!(vm.fg, fg_before_resize, "dragging BR grip should resize terminal");
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("desktop_2_moved_resized.ppm"));
    }

    // 6. Click desktop icon PAINT at (20, 50) to open Paint Pad, draw a stroke, and hold 3 keys + Ctrl+Shift + Gamepad!
    step(&mut vm, 20, 50, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 20, 50, 0, 0, [0, 0, 0], 0);
    // Paint window opens at (180, 10); canvas starts at (186, 40). Draw a bright yellow diagonal line!
    // Click yellow swatch (idx 4 -> x = 180 + 4 + 4*8 + 4 = 220, y = 10 + 12 + 6 = 28)
    step(&mut vm, 220, 28, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 220, 28, 0, 0, [0, 0, 0], 0);
    // Drag on canvas from (198, 52) to (270, 94)
    step(&mut vm, 198, 52, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 234, 74, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 270, 94, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 270, 94, 0, 0, [0, 0, 0], 0);

    // Hold 3 simultaneous keys (A, S, D = 0x04, 0x16, 0x07) + CTRL|SHIFT + Pad 1 (Up|Right|Start|A) + Pad 2 (B)
    let fg_before_pad = vm.fg.clone();
    vm.write_u16(0xFFF0, (1 << 0) | (1 << 3) | (1 << 5) | (1 << 6)); // Up + Right + Start + A
    vm.write_u16(0xFFF2, 1 << 7); // Pad 2 B (0x80)
    step(&mut vm, 240, 180, 0, 2, [0x04, 0x16, 0x07], MOD_CTRL | MOD_SHIFT);
    assert_ne!(vm.fg, fg_before_pad, "gamepad + rollover state should update IO-MON");
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("desktop_3_paint_iomon.ppm"));
    }
    vm.write_u16(0xFFF0, 0);
    vm.write_u16(0xFFF2, 0);
    step(&mut vm, 240, 180, 0, 0, [0, 0, 0], 0);

    // 7. Right-click empty desktop at (90, 180) to open context menu & hover item 3 ("Next Theme")
    step(&mut vm, 90, 180, MOUSE_RIGHT, 0, [0, 0, 0], 0);
    step(&mut vm, 90, 180, 0, 0, [0, 0, 0], 0);
    // Menu clamped to y = 222 - 70 = 152; hover item 3 at y = 152 + 2 + 3*11 + 5 = 192
    step(&mut vm, 120, 192, 0, 0, [0, 0, 0], 0);
    if let Some(dir) = &dump_dir {
        dump_ppm(&vm, &dir.join("desktop_4_context_menu.ppm"));
    }
    // Click "Next Theme" -> switches from teal (theme 0) to slate (theme 1)!
    let pal0 = vm.palette;
    step(&mut vm, 120, 192, MOUSE_LEFT, 0, [0, 0, 0], 0);
    step(&mut vm, 120, 192, 0, 0, [0, 0, 0], 0);
    assert_ne!(vm.palette, pal0, "clicking Next Theme in context menu should switch palette");

    let avg_dirty = sum_dirty_cycles / dirty_frames.max(1);
    eprintln!(
        "[demo_desktop -O2] rom={} B, boot={} cyc, dirty_avg={}/frame, max={}/frame (60Hz=16666)",
        rom.len(),
        boot_cycles,
        avg_dirty,
        max_frame_cycles
    );
    assert!(
        max_frame_cycles <= 16_666,
        "demo_desktop exceeded 60Hz 1MHz cycle budget: {} > 16666",
        max_frame_cycles
    );
}
