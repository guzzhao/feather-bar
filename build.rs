fn main() {
    #[cfg(target_os = "windows")]
    {
        let manifest = std::path::Path::new("app.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        if let Ok(abs) = std::fs::canonicalize(manifest) {
            println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
            println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", abs.display());
        }

        let ico_path = std::path::Path::new("assets/app.ico");
        println!("cargo:rerun-if-changed={}", ico_path.display());
        if let Ok(ico) = std::fs::read(ico_path) {
            if let Some(res_bytes) = compile_app_res(&ico) {
                if let Ok(out_dir) = std::env::var("OUT_DIR") {
                    let res_path = std::path::Path::new(&out_dir).join("app.res");
                    if std::fs::write(&res_path, res_bytes).is_ok() {
                        println!("cargo:rustc-link-arg-bins={}", res_path.display());
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn push_res_entry(
    out: &mut Vec<u8>,
    res_type: u16,
    res_id: u16,
    mem_flags: u16,
    lang_id: u16,
    data: &[u8],
) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&mem_flags.to_le_bytes());
    out.extend_from_slice(&lang_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

#[cfg(target_os = "windows")]
fn ver_node(key: &str, w_type: u16, val_len: u16, value: &[u8], children: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&val_len.to_le_bytes());
    buf.extend_from_slice(&w_type.to_le_bytes());
    for u in key.encode_utf16().chain(std::iter::once(0)) {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
    buf.extend_from_slice(value);
    if !children.is_empty() {
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
        buf.extend_from_slice(children);
    }
    let total = u16::try_from(buf.len()).unwrap_or(u16::MAX);
    buf[0..2].copy_from_slice(&total.to_le_bytes());
    buf
}

#[cfg(target_os = "windows")]
fn ver_string_entry(key: &str, val: &str) -> Vec<u8> {
    let utf16: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
    let mut bytes = Vec::with_capacity(utf16.len() * 2);
    for u in &utf16 {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut node = ver_node(key, 1, utf16.len() as u16, &bytes, &[]);
    while !node.len().is_multiple_of(4) {
        node.push(0);
    }
    node
}

#[cfg(target_os = "windows")]
fn build_version_info_bytes() -> Vec<u8> {
    let mut fixed = Vec::with_capacity(52);
    for word in [
        0xFEEF_04BDu32, // dwSignature
        0x0001_0000,    // dwStrucVersion
        0x0000_0001,    // dwFileVersionMS (0.1)
        0x0000_0000,    // dwFileVersionLS (0.0)
        0x0000_0001,    // dwProductVersionMS
        0x0000_0000,    // dwProductVersionLS
        0x0000_003F,    // dwFileFlagsMask
        0x0000_0000,    // dwFileFlags
        0x0004_0004,    // dwFileOS (VOS_NT_WINDOWS32)
        0x0000_0001,    // dwFileType (VFT_APP)
        0x0000_0000,    // dwFileSubtype
        0x0000_0000,    // dwFileDateMS
        0x0000_0000,    // dwFileDateLS
    ] {
        fixed.extend_from_slice(&word.to_le_bytes());
    }

    let mut string_entries = Vec::new();
    for (k, v) in [
        ("FileDescription", "FeatherBar"),
        ("FileVersion", "0.1.0.0"),
        ("InternalName", "feather-bar.exe"),
        ("OriginalFilename", "feather-bar.exe"),
        ("ProductName", "FeatherBar"),
        ("ProductVersion", "0.1.0.0"),
    ] {
        string_entries.extend_from_slice(&ver_string_entry(k, v));
    }
    let string_table = ver_node("040904b0", 1, 0, &[], &string_entries);
    let string_file_info = ver_node("StringFileInfo", 1, 0, &[], &string_table);

    let translation = [0x09u8, 0x04, 0xB0, 0x04]; // 0x0409, 1200
    let var_entry = ver_node("Translation", 0, 4, &translation, &[]);
    let var_file_info = ver_node("VarFileInfo", 1, 0, &[], &var_entry);

    let mut children = Vec::new();
    children.extend_from_slice(&string_file_info);
    while !children.len().is_multiple_of(4) {
        children.push(0);
    }
    children.extend_from_slice(&var_file_info);

    ver_node("VS_VERSION_INFO", 0, 52, &fixed, &children)
}

#[cfg(target_os = "windows")]
fn compile_app_res(ico: &[u8]) -> Option<Vec<u8>> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }

    let mut out = Vec::with_capacity(ico.len() + 1024);
    // Win32 .res 规范要求的空前置资源头 (32 字节)
    push_res_entry(&mut out, 0, 0, 0, 0, &[]);

    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&ico[..6]);

    for i in 0..count {
        let entry = &ico[6 + i * 16..6 + (i + 1) * 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let img = ico.get(offset..offset.checked_add(bytes_in_res)?)?;
        let icon_id = u16::try_from(i + 1).ok()?;
        push_res_entry(&mut out, 3, icon_id, 0x1010, 0x0409, img);
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    // RT_GROUP_ICON = 14, 资源 ID = 1
    push_res_entry(&mut out, 14, 1, 0x1030, 0x0409, &group);
    // RT_VERSION = 16, 资源 ID = 1
    let ver = build_version_info_bytes();
    push_res_entry(&mut out, 16, 1, 0x0030, 0x0409, &ver);
    Some(out)
}
