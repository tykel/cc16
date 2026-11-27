//! Compact spec-derived Chip16 v2.0 VM oracle for end-to-end compiler verification.
//! Strictly follows `chip16.wiki/Machine-Specification.md` and `Instructions.md`.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    pub c: bool,
    pub z: bool,
    pub o: bool,
    pub n: bool,
}

#[allow(dead_code)]
pub struct Chip16Vm {
    pub r: [u16; 16],
    pub pc: u16,
    pub sp: u16,
    pub flags: Flags,
    pub mem: Vec<u8>,
    pub fg: Vec<u8>,
    pub bgc: u8,
    pub sw: u8,
    pub sh: u8,
    pub hflip: bool,
    pub vflip: bool,
    pub snd_channel: u8,
    pub snd_playing: [bool; 4],
    pub snd_freq: [u16; 4],
    pub snd_dur: [u16; 4],
    pub snd_ad: [u8; 4],
    pub snd_vtsr: [u16; 4],
    pub palette: [[u8; 3]; 16], // Canonical RGB per color index
    pub vblnk_hit: bool,
    rng_state: u32,
}

#[allow(dead_code)]
impl Chip16Vm {
    pub fn from_c16(rom: &[u8]) -> Result<Self, String> {
        let mut mem = vec![0u8; 65536];
        let pc;
        if rom.len() >= 16 && &rom[0..4] == b"CH16" {
            let rom_size = u32::from_le_bytes([rom[6], rom[7], rom[8], rom[9]]) as usize;
            pc = u16::from_le_bytes([rom[10], rom[11]]);
            let payload = &rom[16..];
            let copy_len = rom_size.min(payload.len()).min(65536);
            mem[..copy_len].copy_from_slice(&payload[..copy_len]);
        } else {
            pc = 0;
            let copy_len = rom.len().min(65536);
            mem[..copy_len].copy_from_slice(&rom[..copy_len]);
        }
        Ok(Self {
            r: [0; 16],
            pc,
            sp: 0xFDF0,
            flags: Flags::default(),
            mem,
            fg: vec![0u8; 320 * 240],
            bgc: 0,
            sw: 0,
            sh: 0,
            hflip: false,
            vflip: false,
            snd_channel: 0,
            snd_playing: [false; 4],
            snd_freq: [0; 4],
            snd_dur: [0; 4],
            snd_ad: [0; 4],
            snd_vtsr: [0; 4],
            palette: [
                [0x00, 0x00, 0x00], [0x00, 0x00, 0x00], [0x88, 0x88, 0x88], [0xBF, 0x39, 0x32],
                [0xDE, 0x7A, 0xAE], [0x4C, 0x3D, 0x21], [0x90, 0x5F, 0x25], [0xE4, 0x94, 0x52],
                [0xEA, 0xD9, 0x79], [0x53, 0x7A, 0x3B], [0xAB, 0xD5, 0x4A], [0x25, 0x2E, 0x38],
                [0x00, 0x46, 0x7F], [0x68, 0xAB, 0xCC], [0xBC, 0xDE, 0xE4], [0xFF, 0xFF, 0xFF],
            ],
            vblnk_hit: false,
            rng_state: 0x12345678,
        })
    }

    pub fn run_until_vblnk(&mut self, max_steps: usize) -> Result<usize, String> {
        self.vblnk_hit = false;
        for step in 0..max_steps {
            self.step()?;
            if self.vblnk_hit {
                return Ok(step + 1);
            }
        }
        Err(format!(
            "Chip16 VM did not hit VBLNK within {} steps (pc=0x{:04x}, sp=0x{:04x}, rf=0x{:04x})",
            max_steps, self.pc, self.sp, self.r[15]
        ))
    }

    fn load_pal_rgb(&mut self, addr: u16) {
        let base = addr as usize;
        for i in 0..16 {
            let r = self.mem[(base + i * 3) & 0xffff];
            let g = self.mem[(base + i * 3 + 1) & 0xffff];
            let b = self.mem[(base + i * 3 + 2) & 0xffff];
            self.palette[i] = [r, g, b];
        }
    }

    pub fn read_u8(&self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }

    pub fn write_u8(&mut self, addr: u16, val: u8) {
        self.mem[addr as usize] = val;
    }

    pub fn read_u16(&self, addr: u16) -> u16 {
        let lo = self.mem[addr as usize];
        let hi = self.mem[addr.wrapping_add(1) as usize];
        u16::from_le_bytes([lo, hi])
    }

    pub fn write_u16(&mut self, addr: u16, val: u16) {
        let le = val.to_le_bytes();
        self.mem[addr as usize] = le[0];
        self.mem[addr.wrapping_add(1) as usize] = le[1];
    }

    pub fn read_cstr(&self, addr: u16) -> String {
        let mut out = Vec::new();
        let mut a = addr as usize;
        while a < 65536 && self.mem[a] != 0 {
            out.push(self.mem[a]);
            a += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Runs until a self-loop halt (`jmp .halt`, i.e., `pc` unchanged) or `max_steps`.
    pub fn run_until_halt(&mut self, max_steps: usize) -> Result<usize, String> {
        for step in 0..max_steps {
            let old_pc = self.pc;
            self.step()?;
            if self.pc == old_pc {
                return Ok(step + 1);
            }
        }
        Err(format!(
            "Chip16 VM did not halt within {} steps (pc=0x{:04x}, sp=0x{:04x}, rf=0x{:04x})",
            max_steps, self.pc, self.sp, self.r[15]
        ))
    }

    fn test_cond(&self, cc: u8) -> bool {
        let f = self.flags;
        match cc & 0x0f {
            0x0 => f.z,
            0x1 => !f.z,
            0x2 => f.n,
            0x3 => !f.n,
            0x4 => !f.n && !f.z,
            0x5 => f.o,
            0x6 => !f.o,
            0x7 => !f.c && !f.z,
            0x8 => !f.c,
            0x9 => f.c,
            0xA => f.c || f.z,
            0xB => (f.o == f.n) && !f.z,
            0xC => f.o == f.n,
            0xD => f.o != f.n,
            0xE => (f.o != f.n) || f.z,
            _ => false,
        }
    }

    fn set_zn(&mut self, res: u16) {
        self.flags.z = res == 0;
        self.flags.n = (res & 0x8000) != 0;
    }

    fn do_add(&mut self, x: u16, y: u16) -> u16 {
        let sum32 = (x as u32) + (y as u32);
        let res = sum32 as u16;
        self.flags.c = sum32 > 0xFFFF;
        let sx = x as i16;
        let sy = y as i16;
        let sr = res as i16;
        self.flags.o = (sr < 0 && sx >= 0 && sy >= 0) || (sr >= 0 && sx < 0 && sy < 0);
        self.set_zn(res);
        res
    }

    fn do_adc(&mut self, x: u16, y: u16) -> u16 {
        let cin = self.flags.c as u32;
        let sum32 = (x as u32) + (y as u32) + cin;
        let res = sum32 as u16;
        self.flags.c = sum32 > 0xFFFF;
        let ssum = (x as i16 as i32) + (y as i16 as i32) + (cin as i32);
        self.flags.o = !(-32768..=32767).contains(&ssum);
        self.set_zn(res);
        res
    }

    fn do_sub(&mut self, x: u16, y: u16) -> u16 {
        let res = x.wrapping_sub(y);
        self.flags.c = x < y;
        let sx = x as i16;
        let sy = y as i16;
        let sr = res as i16;
        self.flags.o = (sx >= 0 && sy < 0 && sr < 0) || (sx < 0 && sy >= 0 && sr >= 0);
        self.set_zn(res);
        res
    }

    fn do_sbb(&mut self, x: u16, y: u16) -> u16 {
        let cin = self.flags.c as u32;
        let res = x.wrapping_sub(y).wrapping_sub(cin as u16);
        self.flags.c = (x as u32) < (y as u32) + cin;
        let sdiff = (x as i16 as i32) - (y as i16 as i32) - (cin as i32);
        self.flags.o = !(-32768..=32767).contains(&sdiff);
        self.set_zn(res);
        res
    }

    fn do_mul(&mut self, x: u16, y: u16) -> u16 {
        let res32 = (x as i16 as i32) * (y as i16 as i32);
        let res = res32 as u16;
        self.flags.c = !(-32768..=32767).contains(&res32);
        self.set_zn(res);
        res
    }

    fn do_muls(&mut self, x: u16, y: u16) -> (u16, u16) {
        let p = (x as i16 as i32) * (y as i16 as i32);
        let lo = p as u16;
        let hi = (p >> 16) as u16;
        self.flags.c = !(-32768..=32767).contains(&p);
        self.flags.z = p == 0;
        self.flags.n = (hi & 0x8000) != 0;
        (hi, lo)
    }

    fn do_mulu(&mut self, x: u16, y: u16) -> (u16, u16) {
        let p = (x as u32) * (y as u32);
        let lo = p as u16;
        let hi = (p >> 16) as u16;
        self.flags.c = hi != 0;
        self.flags.z = p == 0;
        self.flags.n = (hi & 0x8000) != 0;
        (hi, lo)
    }

    fn do_div(&mut self, x: u16, y: u16) -> Result<u16, String> {
        let sx = x as i16;
        let sy = y as i16;
        if sy == 0 {
            return Err("division by zero".to_string());
        }
        let q = sx.wrapping_div(sy) as u16;
        let r = sx.wrapping_rem(sy);
        self.flags.c = r != 0;
        self.set_zn(q);
        Ok(q)
    }

    fn do_divu(&mut self, x: u16, y: u16) -> Result<u16, String> {
        if y == 0 {
            return Err("unsigned division by zero".to_string());
        }
        let q = x / y;
        let r = x % y;
        self.flags.c = r != 0;
        self.set_zn(q);
        Ok(q)
    }

    fn do_mod(&mut self, x: u16, y: u16) -> Result<u16, String> {
        let sx = x as i16;
        let sy = y as i16;
        if sy == 0 {
            return Err("modulo by zero".to_string());
        }
        let m = (((sx as i32 % sy as i32) + sy as i32) % sy as i32) as i16 as u16;
        self.set_zn(m);
        Ok(m)
    }

    fn do_rem(&mut self, x: u16, y: u16) -> Result<u16, String> {
        let sx = x as i16;
        let sy = y as i16;
        if sy == 0 {
            return Err("remainder by zero".to_string());
        }
        let r = sx.wrapping_rem(sy) as u16;
        self.set_zn(r);
        Ok(r)
    }

    fn do_remu(&mut self, x: u16, y: u16) -> Result<u16, String> {
        if y == 0 {
            return Err("unsigned remainder by zero".to_string());
        }
        let r = x % y;
        self.set_zn(r);
        Ok(r)
    }

    fn do_divrs(&mut self, x: u16, y: u16) -> Result<(u16, u16), String> {
        let sx = x as i16;
        let sy = y as i16;
        if sy == 0 {
            return Err("division by zero".to_string());
        }
        let q = sx.wrapping_div(sy) as u16;
        let r = sx.wrapping_rem(sy) as u16;
        self.flags.c = r != 0;
        self.set_zn(q);
        Ok((q, r))
    }

    fn do_divru(&mut self, x: u16, y: u16) -> Result<(u16, u16), String> {
        if y == 0 {
            return Err("unsigned division by zero".to_string());
        }
        let q = x / y;
        let r = x % y;
        self.flags.c = r != 0;
        self.set_zn(q);
        Ok((q, r))
    }

    fn do_rnd(&mut self, max_val: u16) -> u16 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1664525)
            .wrapping_add(1013904223);
        let v = (self.rng_state >> 16) as u32;
        let max = (max_val as u32) + 1;
        (v % max) as u16
    }

    fn do_drw(&mut self, x: i16, y: i16, addr: u16) {
        let w = self.sw as i32;
        let h = self.sh as i32;
        let x = x as i32;
        let y = y as i32;
        if x > 319 || y > 239 || w == 0 || h == 0 || y + h <= 0 || x + w * 2 <= 0 {
            self.flags.c = false;
            return;
        }
        let mut hit = false;
        for row in 0..h {
            let sy = y + row;
            if !(0..240).contains(&sy) {
                continue;
            }
            let src_row = if self.vflip { h - 1 - row } else { row };
            for col in 0..w {
                let src_col = if self.hflip { w - 1 - col } else { col };
                let p = self.mem[(addr as usize + (src_row * w + src_col) as usize) & 0xffff];
                let (hp, lp) = if self.hflip {
                    (p & 0x0f, p >> 4)
                } else {
                    (p >> 4, p & 0x0f)
                };
                let sx0 = x + col * 2;
                let sx1 = sx0 + 1;
                if hp != 0 && (0..320).contains(&sx0) {
                    let idx = (sy * 320 + sx0) as usize;
                    if self.fg[idx] != 0 {
                        hit = true;
                    }
                    self.fg[idx] = hp;
                }
                if lp != 0 && (0..320).contains(&sx1) {
                    let idx = (sy * 320 + sx1) as usize;
                    if self.fg[idx] != 0 {
                        hit = true;
                    }
                    self.fg[idx] = lp;
                }
            }
        }
        self.flags.c = hit;
    }

    fn do_rect(&mut self, x: i16, y: i16, color: u8) {
        let w_px = (self.sw as i32) * 2;
        let h = self.sh as i32;
        let x = x as i32;
        let y = y as i32;
        let c = color & 0x0f;
        if x > 319 || y > 239 || w_px == 0 || h == 0 || y + h <= 0 || x + w_px <= 0 {
            self.flags.c = false;
            return;
        }
        let x0 = x.max(0);
        let x1 = (x + w_px).min(320);
        let y0 = y.max(0);
        let y1 = (y + h).min(240);
        let mut hit = false;
        for sy in y0..y1 {
            let row_base = (sy * 320) as usize;
            for sx in x0..x1 {
                let idx = row_base + (sx as usize);
                if self.fg[idx] != 0 {
                    hit = true;
                }
                self.fg[idx] = c;
            }
        }
        self.flags.c = hit;
    }

    pub fn step(&mut self) -> Result<(), String> {
        let a = self.pc as usize;
        let op = self.mem[a];
        let yx = self.mem[(a + 1) & 0xffff];
        let ll = self.mem[(a + 2) & 0xffff];
        let hh = self.mem[(a + 3) & 0xffff];
        let imm = u16::from_le_bytes([ll, hh]);
        let x = (yx & 0x0f) as usize;
        let y = (yx >> 4) as usize;
        let z = (ll & 0x0f) as usize;
        let z_hi = (ll >> 4) as usize;

        self.pc = self.pc.wrapping_add(4);

        match op {
            // 0x Misc / Video / Audio
            0x00 => {} // NOP
            0x01 => {
                self.fg.fill(0);
                self.bgc = 0;
            }
            0x02 => {
                self.vblnk_hit = true;
            }
            0x03 => self.bgc = ll & 0x0f,
            0x04 => {
                self.sw = ll;
                self.sh = hh;
            }
            0x05 => self.do_drw(self.r[x] as i16, self.r[y] as i16, imm),
            0x06 => self.do_drw(self.r[x] as i16, self.r[y] as i16, self.r[z]),
            0x07 => self.r[x] = self.do_rnd(imm),
            0x08 => {
                self.hflip = (hh & 2) != 0;
                self.vflip = (hh & 1) != 0;
            }
            0x09 => {
                self.snd_playing = [false; 4];
            }
            0x0A => {
                let ch = self.snd_channel as usize;
                self.snd_playing[ch] = true;
                self.snd_freq[ch] = 500;
                self.snd_dur[ch] = imm;
            }
            0x0B => {
                let ch = self.snd_channel as usize;
                self.snd_playing[ch] = true;
                self.snd_freq[ch] = 1000;
                self.snd_dur[ch] = imm;
            }
            0x0C => {
                let ch = self.snd_channel as usize;
                self.snd_playing[ch] = true;
                self.snd_freq[ch] = 1500;
                self.snd_dur[ch] = imm;
            }
            0x0D => {
                let ch = self.snd_channel as usize;
                self.snd_playing[ch] = true;
                self.snd_freq[ch] = self.r[x];
                self.snd_dur[ch] = imm;
            }
            0x0E => {
                let ch = self.snd_channel as usize;
                self.snd_ad[ch] = yx;
                self.snd_vtsr[ch] = imm;
            }
            0x0F => self.snd_channel = ll & 0x03,

            // 1x Jumps & Calls
            0x10 => self.pc = imm,
            0x11 => {
                if self.flags.c {
                    self.pc = imm;
                }
            }
            0x12 => {
                if self.test_cond(yx) {
                    self.pc = imm;
                }
            }
            0x13 => {
                if self.r[x] == self.r[y] {
                    self.pc = imm;
                }
            }
            0x14 => {
                self.write_u16(self.sp, self.pc);
                self.sp = self.sp.wrapping_add(2);
                self.pc = imm;
            }
            0x15 => {
                self.sp = self.sp.wrapping_sub(2);
                self.pc = self.read_u16(self.sp);
            }
            0x16 => self.pc = self.r[x],
            0x17 => {
                if self.test_cond(yx) {
                    self.write_u16(self.sp, self.pc);
                    self.sp = self.sp.wrapping_add(2);
                    self.pc = imm;
                }
            }
            0x18 => {
                self.write_u16(self.sp, self.pc);
                self.sp = self.sp.wrapping_add(2);
                self.pc = self.r[x];
            }

            // 2x Loads, Moves & Conditionals
            0x20 => self.r[x] = imm,
            0x21 => self.sp = imm,
            0x22 => self.r[x] = self.read_u16(imm),
            0x23 => self.r[x] = self.read_u16(self.r[y].wrapping_add(imm)),
            0x24 => self.r[x] = self.r[y],
            0x25 => self.r[x] = self.mem[imm as usize] as u16,
            0x26 => self.r[x] = self.mem[self.r[y].wrapping_add(imm) as usize] as u16,
            0x27 => self.r[x] = (self.mem[imm as usize] as i8 as i16) as u16,
            0x28 => self.r[x] = (self.mem[self.r[y].wrapping_add(imm) as usize] as i8 as i16) as u16,
            0x29 => self.r[x] = if self.test_cond(ll) { 1 } else { 0 },
            0x2A => {
                if self.test_cond(ll) {
                    self.r[x] = self.r[y];
                }
            }
            0x2B => self.r[x] = self.sp,
            0x2C => self.sp = self.r[x],
            0x2D => self.r[x] = self.read_u16(self.sp.wrapping_add(imm)),
            0x2E => self.r[x] = self.mem[self.sp.wrapping_add(imm) as usize] as u16,
            0x2F => {
                self.r[x] = (self.mem[self.sp.wrapping_add(imm) as usize] as i8 as i16) as u16
            }

            // 3x Stores
            0x30 => self.write_u16(imm, self.r[x]),
            0x31 => self.write_u16(self.r[y].wrapping_add(imm), self.r[x]),
            0x32 => self.mem[imm as usize] = (self.r[x] & 0xFF) as u8,
            0x33 => self.mem[self.r[y].wrapping_add(imm) as usize] = (self.r[x] & 0xFF) as u8,
            0x34 => self.write_u16(self.sp.wrapping_add(imm), self.r[x]),
            0x35 => self.mem[self.sp.wrapping_add(imm) as usize] = (self.r[x] & 0xFF) as u8,

            // 4x Add / Adc
            0x40 => self.r[x] = self.do_add(self.r[x], imm),
            0x41 => self.r[x] = self.do_add(self.r[x], self.r[y]),
            0x42 => self.r[z] = self.do_add(self.r[x], self.r[y]),
            0x43 => self.r[x] = self.do_adc(self.r[x], imm),
            0x44 => self.r[z] = self.do_adc(self.r[x], self.r[y]),

            // 5x Sub / Cmp / Sbb
            0x50 => self.r[x] = self.do_sub(self.r[x], imm),
            0x51 => self.r[x] = self.do_sub(self.r[x], self.r[y]),
            0x52 => self.r[z] = self.do_sub(self.r[x], self.r[y]),
            0x53 => {
                let _ = self.do_sub(self.r[x], imm);
            }
            0x54 => {
                let _ = self.do_sub(self.r[x], self.r[y]);
            }
            0x55 => self.r[x] = self.do_sbb(self.r[x], imm),
            0x56 => self.r[z] = self.do_sbb(self.r[x], self.r[y]),

            // 6x And / Tst
            0x60 => {
                self.r[x] &= imm;
                self.set_zn(self.r[x]);
            }
            0x61 => {
                self.r[x] &= self.r[y];
                self.set_zn(self.r[x]);
            }
            0x62 => {
                self.r[z] = self.r[x] & self.r[y];
                self.set_zn(self.r[z]);
            }
            0x63 => {
                let v = self.r[x] & imm;
                self.set_zn(v);
            }
            0x64 => {
                let v = self.r[x] & self.r[y];
                self.set_zn(v);
            }

            // 7x Or
            0x70 => {
                self.r[x] |= imm;
                self.set_zn(self.r[x]);
            }
            0x71 => {
                self.r[x] |= self.r[y];
                self.set_zn(self.r[x]);
            }
            0x72 => {
                self.r[z] = self.r[x] | self.r[y];
                self.set_zn(self.r[z]);
            }

            // 8x Xor
            0x80 => {
                self.r[x] ^= imm;
                self.set_zn(self.r[x]);
            }
            0x81 => {
                self.r[x] ^= self.r[y];
                self.set_zn(self.r[x]);
            }
            0x82 => {
                self.r[z] = self.r[x] ^ self.r[y];
                self.set_zn(self.r[z]);
            }

            // 9x Mul / Muls / Mulu
            0x90 => self.r[x] = self.do_mul(self.r[x], imm),
            0x91 => self.r[x] = self.do_mul(self.r[x], self.r[y]),
            0x92 => self.r[z] = self.do_mul(self.r[x], self.r[y]),
            0x93 => {
                let (hi, lo) = self.do_muls(self.r[x], self.r[y]);
                // Byte 2 = LH: low nibble = H (z), high nibble = L (z_hi); write RL then RH
                self.r[z_hi] = lo;
                self.r[z] = hi;
            }
            0x94 => {
                let (hi, lo) = self.do_mulu(self.r[x], self.r[y]);
                self.r[z_hi] = lo;
                self.r[z] = hi;
            }

            // Ax Div / Mod / Rem / Divu / Remu / Divrs / Divru
            0xA0 => self.r[x] = self.do_div(self.r[x], imm)?,
            0xA1 => self.r[x] = self.do_div(self.r[x], self.r[y])?,
            0xA2 => self.r[z] = self.do_div(self.r[x], self.r[y])?,
            0xA3 => self.r[x] = self.do_mod(self.r[x], imm)?,
            0xA4 => self.r[x] = self.do_mod(self.r[x], self.r[y])?,
            0xA5 => self.r[z] = self.do_mod(self.r[x], self.r[y])?,
            0xA6 => self.r[x] = self.do_rem(self.r[x], imm)?,
            0xA7 => self.r[x] = self.do_rem(self.r[x], self.r[y])?,
            0xA8 => self.r[z] = self.do_rem(self.r[x], self.r[y])?,
            0xA9 => self.r[x] = self.do_divu(self.r[x], imm)?,
            0xAA => self.r[z] = self.do_divu(self.r[x], self.r[y])?,
            0xAB => self.r[x] = self.do_remu(self.r[x], imm)?,
            0xAC => self.r[z] = self.do_remu(self.r[x], self.r[y])?,
            0xAD => {
                let (q, r) = self.do_divrs(self.r[x], self.r[y])?;
                // Byte 2 = RQ: low nibble = Q (z), high nibble = R (z_hi); write RR then RQ
                self.r[z_hi] = r;
                self.r[z] = q;
            }
            0xAE => {
                let (q, r) = self.do_divru(self.r[x], self.r[y])?;
                self.r[z_hi] = r;
                self.r[z] = q;
            }

            // Bx Shifts
            0xB0 => {
                let n = (ll & 0x0f) as u32;
                self.r[x] = self.r[x].wrapping_shl(n);
                self.set_zn(self.r[x]);
            }
            0xB1 => {
                let n = (ll & 0x0f) as u32;
                self.r[x] = self.r[x].wrapping_shr(n);
                self.set_zn(self.r[x]);
            }
            0xB2 => {
                let n = (ll & 0x0f) as u32;
                self.r[x] = ((self.r[x] as i16).wrapping_shr(n)) as u16;
                self.set_zn(self.r[x]);
            }
            0xB3 => {
                let n = (self.r[y] & 0x0f) as u32;
                self.r[x] = self.r[x].wrapping_shl(n);
                self.set_zn(self.r[x]);
            }
            0xB4 => {
                let n = (self.r[y] & 0x0f) as u32;
                self.r[x] = self.r[x].wrapping_shr(n);
                self.set_zn(self.r[x]);
            }
            0xB5 => {
                let n = (self.r[y] & 0x0f) as u32;
                self.r[x] = ((self.r[x] as i16).wrapping_shr(n)) as u16;
                self.set_zn(self.r[x]);
            }

            // Cx Stack
            0xC0 => {
                self.write_u16(self.sp, self.r[x]);
                self.sp = self.sp.wrapping_add(2);
            }
            0xC1 => {
                self.sp = self.sp.wrapping_sub(2);
                self.r[x] = self.read_u16(self.sp);
            }
            0xC2 => {
                for i in 0..16 {
                    self.write_u16(self.sp, self.r[i]);
                    self.sp = self.sp.wrapping_add(2);
                }
            }
            0xC3 => {
                for i in (0..16).rev() {
                    self.sp = self.sp.wrapping_sub(2);
                    self.r[i] = self.read_u16(self.sp);
                }
            }
            0xC4 => {
                let f = ((self.flags.c as u16) << 1)
                    | ((self.flags.z as u16) << 2)
                    | ((self.flags.o as u16) << 6)
                    | ((self.flags.n as u16) << 7);
                self.write_u16(self.sp, f);
                self.sp = self.sp.wrapping_add(2);
            }
            0xC5 => {
                self.sp = self.sp.wrapping_sub(2);
                let f = self.mem[self.sp as usize];
                self.flags.c = (f & (1 << 1)) != 0;
                self.flags.z = (f & (1 << 2)) != 0;
                self.flags.o = (f & (1 << 6)) != 0;
                self.flags.n = (f & (1 << 7)) != 0;
            }
            0xC6 => {
                let sum32 = (self.sp as u32) + (imm as u32);
                self.sp = sum32 as u16;
                self.flags.c = sum32 > 0xFFFF;
                self.flags.z = self.sp == 0;
            }

            // Dx Palette (16 entries x 3 bytes canonical R, G, B)
            0xD0 => self.load_pal_rgb(imm),
            0xD1 => self.load_pal_rgb(self.r[x]),

            // Ex Not / Neg
            0xE0 => {
                self.r[x] = !imm;
                self.set_zn(self.r[x]);
            }
            0xE1 => {
                self.r[x] = !self.r[x];
                self.set_zn(self.r[x]);
            }
            0xE2 => {
                self.r[x] = !self.r[y];
                self.set_zn(self.r[x]);
            }
            0xE3 => {
                self.r[x] = imm.wrapping_neg();
                self.set_zn(self.r[x]);
            }
            0xE4 => {
                self.r[x] = self.r[x].wrapping_neg();
                self.set_zn(self.r[x]);
            }
            0xE5 => {
                self.r[x] = self.r[y].wrapping_neg();
                self.set_zn(self.r[x]);
            }

            // Fx Register-Operand Video/Audio/RNG & Clipped Fill
            0xF0 => {
                self.sw = (self.r[x] & 0xFF) as u8;
                self.sh = (self.r[y] & 0xFF) as u8;
            }
            0xF1 => self.do_rect(self.r[x] as i16, self.r[y] as i16, (self.r[z] & 0x0f) as u8),
            0xF2 => self.bgc = (self.r[x] & 0x0f) as u8,
            0xF3 => {
                self.hflip = ((self.r[x] >> 1) & 1) != 0;
                self.vflip = (self.r[x] & 1) != 0;
            }
            0xF4 => self.r[x] = self.do_rnd(self.r[y]),
            0xF5 => self.snd_channel = (self.r[x] & 0x03) as u8,
            0xF6 => {
                self.snd_playing[self.snd_channel as usize] = false;
            }
            0xF7 => {
                let ch = self.snd_channel as usize;
                self.snd_playing[ch] = true;
                self.snd_freq[ch] = self.r[x];
                self.snd_dur[ch] = self.r[y];
            }
            0xF8 => {
                let ch = self.snd_channel as usize;
                self.snd_ad[ch] = (self.r[x] & 0xFF) as u8;
                self.snd_vtsr[ch] = self.r[y];
            }

            _ => {
                return Err(format!(
                    "unknown Chip16 opcode 0x{:02x} at pc=0x{:04x}",
                    op,
                    self.pc.wrapping_sub(4)
                ));
            }
        }
        Ok(())
    }
}
