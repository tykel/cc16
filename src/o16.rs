use std::collections::HashSet;
use std::fs;
use std::path::Path;

const O16_MAGIC: &[u8; 8] = b"AS16O16\0";

#[derive(Debug, Clone)]
pub struct O16Summary {
    pub defined_globals: HashSet<String>,
    pub referenced_globals: HashSet<String>,
}

/// Parses an `as16` v2 `.o16` relocatable object file to extract defined global symbols
/// and referenced external global symbols (for lazy static-archive-style runtime linking).
pub fn scan_o16(path: &Path) -> Result<O16Summary, String> {
    let data = fs::read(path)
        .map_err(|e| format!("failed to read object '{}': {}", path.display(), e))?;
    parse_o16_bytes(&data)
        .map_err(|e| format!("invalid .o16 '{}': {}", path.display(), e))
}

pub fn parse_o16_bytes(data: &[u8]) -> Result<O16Summary, String> {
    let mut pos = 0usize;
    if data.len() < 8 + 7 * 4 {
        return Err("truncated header".to_string());
    }
    if &data[0..8] != O16_MAGIC {
        return Err("bad magic".to_string());
    }
    pos += 8;

    let read_u32 = |data: &[u8], pos: &mut usize| -> Result<u32, String> {
        if *pos + 4 > data.len() {
            return Err("unexpected EOF reading u32".to_string());
        }
        let v = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
        *pos += 4;
        Ok(v)
    };

    let read_str = |data: &[u8], pos: &mut usize| -> Result<String, String> {
        let len = read_u32(data, pos)? as usize;
        if *pos + len > data.len() {
            return Err("unexpected EOF reading string".to_string());
        }
        let s = String::from_utf8_lossy(&data[*pos..*pos + len]).into_owned();
        *pos += len;
        Ok(s)
    };

    let version = read_u32(data, &mut pos)?;
    if version != 2 {
        return Err(format!("unsupported .o16 version {}", version));
    }
    let size = read_u32(data, &mut pos)? as usize;
    let num_symbols = read_u32(data, &mut pos)? as usize;
    let num_relocs = read_u32(data, &mut pos)? as usize;
    let _start_count = read_u32(data, &mut pos)?;
    let _start_current = read_u32(data, &mut pos)?;
    let _obj_ver = read_u32(data, &mut pos)?;

    let start_expr = read_str(data, &mut pos)?;

    // Skip section bytes
    if pos + size > data.len() {
        return Err("unexpected EOF skipping section bytes".to_string());
    }
    pos += size;

    let mut defined_globals = HashSet::new();
    let mut defined_all = HashSet::new();
    for _ in 0..num_symbols {
        let _value = read_u32(data, &mut pos)?;
        let is_local = read_u32(data, &mut pos)?;
        let _is_label = read_u32(data, &mut pos)?;
        let name = read_str(data, &mut pos)?;
        defined_all.insert(name.clone());
        if is_local == 0 && !name.starts_with('.') {
            defined_globals.insert(name);
        }
    }

    let mut referenced = HashSet::new();
    extract_expr_idents(&start_expr, &mut referenced);
    for _ in 0..num_relocs {
        let _offset = read_u32(data, &mut pos)?;
        let _width = read_u32(data, &mut pos)?;
        let _cur_addr = read_u32(data, &mut pos)?;
        let expr = read_str(data, &mut pos)?;
        extract_expr_idents(&expr, &mut referenced);
    }

    let referenced_globals = referenced
        .into_iter()
        .filter(|sym| !sym.starts_with('.') && !defined_all.contains(sym))
        .collect();

    Ok(O16Summary {
        defined_globals,
        referenced_globals,
    })
}

/// Extracts `as16` symbol identifiers from an expression string (skipping numeric literals).
fn extract_expr_idents(expr: &str, out: &mut HashSet<String>) {
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() || b == b'#' {
            // Skip entire numeric literal (including 0x..., 0b...)
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'.' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            out.insert(expr[start..i].to_string());
            continue;
        }
        i += 1;
    }
}
