//! Codificador y decodificador desde cero de Apple Binary Plist (`bplist00`)
//! utilizado por AirPlay (`/info`, `SETUP`, `/feedback`, etc.).

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Plist {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Data(Vec<u8>),
    String(String),
    Array(Vec<Plist>),
    Dict(BTreeMap<String, Plist>),
}

impl Plist {
    pub fn dict(entries: &[(&str, Plist)]) -> Self {
        let mut map = BTreeMap::new();
        for (k, v) in entries {
            map.insert((*k).to_string(), v.clone());
        }
        Plist::Dict(map)
    }

    pub fn as_dict(&self) -> Option<&BTreeMap<String, Plist>> {
        match self {
            Plist::Dict(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Plist]> {
        match self {
            Plist::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Plist::Data(d) => Some(d.as_slice()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Plist::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Plist::Int(n) => Some(*n),
            _ => None,
        }
    }
}

// ============================================================================
// Decodificador bplist00
// ============================================================================

pub fn decode(data: &[u8]) -> Result<Plist, String> {
    if data.len() < 40 || &data[..8] != b"bplist00" {
        return Err("bplist00: cabecera inválida".into());
    }

    let trailer = &data[data.len() - 32..];
    let offset_int_size = trailer[6] as usize;
    let object_ref_size = trailer[7] as usize;
    let num_objects = u64::from_be_bytes(trailer[8..16].try_into().unwrap()) as usize;
    let top_object = u64::from_be_bytes(trailer[16..24].try_into().unwrap()) as usize;
    let offset_table_offset = u64::from_be_bytes(trailer[24..32].try_into().unwrap()) as usize;

    if offset_int_size == 0
        || offset_int_size > 8
        || object_ref_size == 0
        || object_ref_size > 8
        || num_objects == 0
        || top_object >= num_objects
    {
        return Err("bplist00: trailer inválido".into());
    }

    let table_bytes = num_objects
        .checked_mul(offset_int_size)
        .ok_or("bplist00: overflow en tabla de offsets")?;
    match offset_table_offset.checked_add(table_bytes) {
        Some(end) if end <= data.len() - 32 => {}
        _ => return Err("bplist00: tabla de offsets fuera de rango".into()),
    }

    let mut offsets = Vec::with_capacity(num_objects);
    for i in 0..num_objects {
        let pos = offset_table_offset + i * offset_int_size;
        offsets.push(read_be_uint(&data[pos..pos + offset_int_size]) as usize);
    }

    let mut budget = MAX_DECODED_OBJECTS;
    decode_object(data, &offsets, object_ref_size, top_object, 0, &mut budget)
}

/// Tope de objetos por mensaje. Un plist puede referenciar el mismo objeto muchas veces: sin tope,
/// unos pocos bytes maliciosos se expandirían hasta agotar la memoria. AirPlay usa unas decenas.
const MAX_DECODED_OBJECTS: usize = 20_000;

/// Devuelve `data[pos..pos + len]` solo si cabe entero (sin desbordar la suma).
fn slice_at<'a>(data: &'a [u8], pos: usize, len: usize, what: &str) -> Result<&'a [u8], String> {
    pos.checked_add(len)
        .and_then(|end| data.get(pos..end))
        .ok_or_else(|| format!("bplist00: {} fuera de rango", what))
}

fn read_be_uint(bytes: &[u8]) -> u64 {
    let mut v = 0u64;
    for &b in bytes {
        v = (v << 8) | (b as u64);
    }
    v
}

fn read_length(data: &[u8], pos: &mut usize, low_nibble: u8) -> Result<usize, String> {
    if low_nibble != 0x0F {
        return Ok(low_nibble as usize);
    }
    if *pos >= data.len() {
        return Err("bplist00: fin inesperado leyendo longitud".into());
    }
    let marker = data[*pos];
    *pos += 1;
    if (marker >> 4) != 0x01 {
        return Err("bplist00: longitud extendida no es entero".into());
    }
    let byte_len = 1usize << (marker & 0x0F);
    if *pos + byte_len > data.len() || byte_len > 8 {
        return Err("bplist00: longitud extendida fuera de rango".into());
    }
    let len = read_be_uint(&data[*pos..*pos + byte_len]) as usize;
    *pos += byte_len;
    Ok(len)
}

fn decode_object(
    data: &[u8],
    offsets: &[usize],
    ref_size: usize,
    index: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<Plist, String> {
    if depth > 64 {
        return Err("bplist00: profundidad máxima excedida".into());
    }
    if *budget == 0 {
        return Err("bplist00: demasiados objetos".into());
    }
    *budget -= 1;
    let mut pos = *offsets
        .get(index)
        .ok_or("bplist00: índice de objeto inválido")?;
    if pos >= data.len() {
        return Err("bplist00: offset fuera de rango".into());
    }

    let marker = data[pos];
    pos += 1;
    let obj_type = marker >> 4;
    let info = marker & 0x0F;

    match obj_type {
        0x0 => match info {
            0x0 => Ok(Plist::Null),
            0x8 => Ok(Plist::Bool(false)),
            0x9 => Ok(Plist::Bool(true)),
            _ => Ok(Plist::Null),
        },
        // Int
        0x1 => {
            let byte_len = 1usize << info;
            if pos + byte_len > data.len() {
                return Err("bplist00: entero fuera de rango".into());
            }
            let val = if byte_len == 8 {
                i64::from_be_bytes(data[pos..pos + 8].try_into().unwrap())
            } else if byte_len <= 8 {
                read_be_uint(&data[pos..pos + byte_len]) as i64
            } else {
                // 16-byte signed int (raro): tomar los 8 bytes bajos
                i64::from_be_bytes(data[pos + byte_len - 8..pos + byte_len].try_into().unwrap())
            };
            Ok(Plist::Int(val))
        }
        // Real
        0x2 => {
            let byte_len = 1usize << info;
            if pos + byte_len > data.len() {
                return Err("bplist00: real fuera de rango".into());
            }
            match byte_len {
                4 => Ok(Plist::Real(
                    f32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as f64,
                )),
                8 => Ok(Plist::Real(f64::from_be_bytes(
                    data[pos..pos + 8].try_into().unwrap(),
                ))),
                _ => Err("bplist00: tamaño de real no soportado".into()),
            }
        }
        // Date (8-byte float)
        0x3 => {
            if pos + 8 > data.len() {
                return Err("bplist00: fecha fuera de rango".into());
            }
            Ok(Plist::Real(f64::from_be_bytes(
                data[pos..pos + 8].try_into().unwrap(),
            )))
        }
        // Data
        0x4 => {
            let len = read_length(data, &mut pos, info)?;
            Ok(Plist::Data(slice_at(data, pos, len, "data")?.to_vec()))
        }
        // ASCII String
        0x5 => {
            let len = read_length(data, &mut pos, info)?;
            let text = slice_at(data, pos, len, "string ASCII")?;
            Ok(Plist::String(String::from_utf8_lossy(text).into_owned()))
        }
        // UTF-16BE String
        0x6 => {
            let count = read_length(data, &mut pos, info)?;
            let byte_len = count.checked_mul(2).ok_or("bplist00: overflow UTF-16")?;
            let u16s: Vec<u16> = slice_at(data, pos, byte_len, "string UTF-16")?
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            Ok(Plist::String(String::from_utf16_lossy(&u16s)))
        }
        // UID
        0x8 => {
            let byte_len = (info as usize) + 1;
            if pos + byte_len > data.len() || byte_len > 8 {
                return Err("bplist00: UID fuera de rango".into());
            }
            Ok(Plist::Int(read_be_uint(&data[pos..pos + byte_len]) as i64))
        }
        // Array
        0xA => {
            let count = read_length(data, &mut pos, info)?;
            let bytes = count.checked_mul(ref_size).ok_or("bplist00: overflow en array")?;
            let refs = slice_at(data, pos, bytes, "array")?;
            let mut arr = Vec::with_capacity(count.min(1024));
            for r in refs.chunks_exact(ref_size) {
                let child_idx = read_be_uint(r) as usize;
                arr.push(decode_object(data, offsets, ref_size, child_idx, depth + 1, budget)?);
            }
            Ok(Plist::Array(arr))
        }
        // Dict
        0xD => {
            let count = read_length(data, &mut pos, info)?;
            // Primero todas las claves y luego todos los valores
            let bytes = count
                .checked_mul(ref_size)
                .and_then(|b| b.checked_mul(2))
                .ok_or("bplist00: overflow en dict")?;
            let refs = slice_at(data, pos, bytes, "dict")?;
            let (keys, vals) = refs.split_at(bytes / 2);
            let mut map = BTreeMap::new();
            for (k, v) in keys.chunks_exact(ref_size).zip(vals.chunks_exact(ref_size)) {
                let k_idx = read_be_uint(k) as usize;
                let v_idx = read_be_uint(v) as usize;
                let key_obj = decode_object(data, offsets, ref_size, k_idx, depth + 1, budget)?;
                let val_obj = decode_object(data, offsets, ref_size, v_idx, depth + 1, budget)?;
                if let Plist::String(k) = key_obj {
                    map.insert(k, val_obj);
                }
            }
            Ok(Plist::Dict(map))
        }
        other => Err(format!("bplist00: tipo no soportado 0x{:X}", other)),
    }
}

// ============================================================================
// Codificador bplist00
// ============================================================================

enum FlatObj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Data(Vec<u8>),
    String(String),
    Array(Vec<usize>),
    Dict(Vec<(usize, usize)>),
}

fn flatten(val: &Plist, objs: &mut Vec<FlatObj>) -> usize {
    let idx = objs.len();
    match val {
        Plist::Null => {
            objs.push(FlatObj::Null);
            idx
        }
        Plist::Bool(b) => {
            objs.push(FlatObj::Bool(*b));
            idx
        }
        Plist::Int(n) => {
            objs.push(FlatObj::Int(*n));
            idx
        }
        Plist::Real(f) => {
            objs.push(FlatObj::Real(*f));
            idx
        }
        Plist::Data(d) => {
            objs.push(FlatObj::Data(d.clone()));
            idx
        }
        Plist::String(s) => {
            objs.push(FlatObj::String(s.clone()));
            idx
        }
        Plist::Array(arr) => {
            objs.push(FlatObj::Null);
            let mut refs = Vec::with_capacity(arr.len());
            for item in arr {
                refs.push(flatten(item, objs));
            }
            objs[idx] = FlatObj::Array(refs);
            idx
        }
        Plist::Dict(map) => {
            objs.push(FlatObj::Null);
            let mut pairs = Vec::with_capacity(map.len());
            for (k, v) in map {
                let k_idx = flatten(&Plist::String(k.clone()), objs);
                let v_idx = flatten(v, objs);
                pairs.push((k_idx, v_idx));
            }
            objs[idx] = FlatObj::Dict(pairs);
            idx
        }
    }
}

fn write_be_uint(out: &mut Vec<u8>, val: u64, size: usize) {
    let bytes = val.to_be_bytes();
    out.extend_from_slice(&bytes[8 - size..]);
}

fn write_length_marker(out: &mut Vec<u8>, obj_type: u8, len: usize) {
    if len < 15 {
        out.push((obj_type << 4) | (len as u8));
    } else {
        out.push((obj_type << 4) | 0x0F);
        write_int(out, len as i64);
    }
}

fn write_int(out: &mut Vec<u8>, n: i64) {
    if n >= 0 && n <= u8::MAX as i64 {
        out.push(0x10);
        out.push(n as u8);
    } else if n >= 0 && n <= u16::MAX as i64 {
        out.push(0x11);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n >= 0 && n <= u32::MAX as i64 {
        out.push(0x12);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(0x13);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

pub fn encode(root: &Plist) -> Vec<u8> {
    let mut objs = Vec::new();
    let top_idx = flatten(root, &mut objs);
    let num_objects = objs.len();
    let ref_size: usize = if num_objects < 256 {
        1
    } else if num_objects < 65536 {
        2
    } else {
        4
    };

    let mut out = Vec::new();
    out.extend_from_slice(b"bplist00");

    let mut offsets = Vec::with_capacity(num_objects);
    for obj in &objs {
        offsets.push(out.len());
        match obj {
            FlatObj::Null => out.push(0x00),
            FlatObj::Bool(false) => out.push(0x08),
            FlatObj::Bool(true) => out.push(0x09),
            FlatObj::Int(n) => write_int(&mut out, *n),
            FlatObj::Real(f) => {
                out.push(0x23);
                out.extend_from_slice(&f.to_be_bytes());
            }
            FlatObj::Data(d) => {
                write_length_marker(&mut out, 0x4, d.len());
                out.extend_from_slice(d);
            }
            FlatObj::String(s) => {
                if s.is_ascii() {
                    write_length_marker(&mut out, 0x5, s.len());
                    out.extend_from_slice(s.as_bytes());
                } else {
                    let u16s: Vec<u16> = s.encode_utf16().collect();
                    write_length_marker(&mut out, 0x6, u16s.len());
                    for u in u16s {
                        out.extend_from_slice(&u.to_be_bytes());
                    }
                }
            }
            FlatObj::Array(refs) => {
                write_length_marker(&mut out, 0xA, refs.len());
                for &r in refs {
                    write_be_uint(&mut out, r as u64, ref_size);
                }
            }
            FlatObj::Dict(pairs) => {
                write_length_marker(&mut out, 0xD, pairs.len());
                for &(k, _) in pairs {
                    write_be_uint(&mut out, k as u64, ref_size);
                }
                for &(_, v) in pairs {
                    write_be_uint(&mut out, v as u64, ref_size);
                }
            }
        }
    }

    let offset_table_offset = out.len();
    let offset_int_size: usize = if offset_table_offset < 256 {
        1
    } else if offset_table_offset < 65536 {
        2
    } else {
        4
    };

    for off in offsets {
        write_be_uint(&mut out, off as u64, offset_int_size);
    }

    // 32-byte trailer
    out.extend_from_slice(&[0u8; 6]);
    out.push(offset_int_size as u8);
    out.push(ref_size as u8);
    out.extend_from_slice(&(num_objects as u64).to_be_bytes());
    out.extend_from_slice(&(top_idx as u64).to_be_bytes());
    out.extend_from_slice(&(offset_table_offset as u64).to_be_bytes());

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bplist_roundtrip_airplay_info() {
        let info = Plist::dict(&[
            ("deviceid", Plist::String("AA:BB:CC:DD:EE:FF".into())),
            ("features", Plist::Int(0x5A7FFFF7)),
            ("model", Plist::String("AppleTV3,2".into())),
            ("pk", Plist::Data(vec![1, 2, 3, 4, 5])),
            (
                "displays",
                Plist::Array(vec![Plist::dict(&[
                    ("width", Plist::Int(1920)),
                    ("height", Plist::Int(1080)),
                    ("refreshRate", Plist::Real(60.0)),
                    ("overscanned", Plist::Bool(false)),
                ])]),
            ),
        ]);

        let encoded = encode(&info);
        assert!(encoded.starts_with(b"bplist00"));
        let decoded = decode(&encoded).expect("bplist decode failed");
        assert_eq!(info, decoded);
    }

    fn raw_plist(objects: &[u8], offsets: &[u8]) -> Vec<u8> {
        let mut out = b"bplist00".to_vec();
        out.extend_from_slice(objects);
        let table = out.len() as u64;
        out.extend_from_slice(offsets);
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 1]);
        out.extend_from_slice(&(offsets.len() as u64).to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&table.to_be_bytes());
        out
    }

    #[test]
    fn huge_lengths_are_rejected_without_panicking() {
        // data, string ASCII, UTF-16, array y dict con longitud de 64 bits gigante
        for marker in [0x4Fu8, 0x5F, 0x6F, 0xAF, 0xDF] {
            for len in [u64::MAX, u64::MAX / 2, u64::MAX - 17, 1 << 40] {
                let mut obj = vec![marker, 0x13];
                obj.extend_from_slice(&len.to_be_bytes());
                obj.extend_from_slice(&[0; 16]);
                assert!(decode(&raw_plist(&obj, &[8])).is_err(), "{:02X} {}", marker, len);
            }
        }
        // Tabla de offsets que desborda la suma
        let mut p = raw_plist(&[0x08], &[8]);
        let n = p.len();
        p[n - 8..].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(decode(&p).is_err());
    }

    #[test]
    fn exponential_references_are_bounded() {
        // 40 arrays encadenados, cada uno con dos referencias al siguiente (2^40 objetos)
        let mut objs = Vec::new();
        let mut offs = Vec::new();
        for i in 0..40u8 {
            offs.push(8 + objs.len() as u8);
            objs.extend_from_slice(&[0xA2, i + 1, i + 1]);
        }
        offs.push(8 + objs.len() as u8);
        objs.push(0x09);
        assert!(decode(&raw_plist(&objs, &offs)).is_err());
    }

    #[test]
    fn corrupted_messages_never_panic() {
        let base = encode(&Plist::dict(&[
            ("streams", Plist::Array(vec![Plist::dict(&[("type", Plist::Int(110))])])),
            ("ekey", Plist::Data(vec![7; 72])),
            ("name", Plist::String("ñandú".into())),
        ]));
        for pos in 0..base.len() {
            for val in [0x00, 0x13, 0x4F, 0x7F, 0xAF, 0xDF, 0xFF] {
                let mut m = base.clone();
                m[pos] = val;
                let _ = decode(&m);
            }
        }
        for cut in 0..base.len() {
            let _ = decode(&base[..cut]);
        }
    }
}
