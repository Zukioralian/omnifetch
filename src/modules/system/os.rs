use crate::utils;
use std::collections::HashMap;

#[allow(clippy::too_many_arguments)] // Output fields are independent and reused by fallback parsers.
fn parse_os_release_into(
    content: &str,
    name: &mut String,
    version: &mut String,
    version_id: &mut String,
    codename: &mut String,
    id: &mut String,
    id_like: &mut String,
    variant: &mut String,
    build_id: &mut String,
) {
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let mut v = v.trim();
        if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')))
        {
            v = &v[1..v.len() - 1];
        }
        match k {
            "PRETTY_NAME" | "DISTRIB_DESCRIPTION" if name.is_empty() => *name = v.to_string(),
            "NAME" if name.is_empty() => *name = v.to_string(),
            "VERSION" if version.is_empty() => *version = v.to_string(),
            "VERSION_ID" | "DISTRIB_RELEASE" if version_id.is_empty() => {
                *version_id = v.to_string()
            }
            "VERSION_CODENAME" | "DISTRIB_CODENAME" if codename.is_empty() => {
                *codename = v.to_string()
            }
            "UBUNTU_CODENAME" if codename.is_empty() => *codename = v.to_string(),
            "ID" | "DISTRIB_ID" if id.is_empty() => *id = v.to_string(),
            "ID_LIKE" if id_like.is_empty() => *id_like = v.to_string(),
            "VARIANT" if variant.is_empty() => *variant = v.to_string(),
            "VARIANT_ID" if variant.is_empty() => *variant = v.to_string(),
            "BUILD_ID" if build_id.is_empty() => *build_id = v.to_string(),
            _ => {}
        }
    }
}

fn read_release(path: &std::ffi::CStr) -> Option<String> {
    let mut buf = std::mem::MaybeUninit::<[u8; 4096]>::uninit();
    match utils::read_small_file_uninit(path, &mut buf) {
        Some(bytes) if bytes.len() < 4096 => std::str::from_utf8(bytes).ok().map(str::to_owned),
        _ => utils::read_to_string(path.to_str().ok()?),
    }
}

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut name = String::new();
    let mut version = String::new();
    let mut version_id = String::new();
    let mut codename = String::new();
    let mut id = String::new();
    let mut id_like = String::new();
    let mut variant = String::new();
    let mut build_id = String::new();

    let mut any_read = false;
    if crate::utils::env_bytes(c"BEDROCK_RESTRICT") != Some(b"1".as_slice())
        && let Some(c) = read_release(c"/bedrock/strata/bedrock/etc/os-release")
    {
        any_read = true;
        parse_os_release_into(
            &c,
            &mut name,
            &mut version,
            &mut version_id,
            &mut codename,
            &mut id,
            &mut id_like,
            &mut variant,
            &mut build_id,
        );
    }
    if let Some(c) = read_release(c"/etc/os-release") {
        any_read = true;
        parse_os_release_into(
            &c,
            &mut name,
            &mut version,
            &mut version_id,
            &mut codename,
            &mut id,
            &mut id_like,
            &mut variant,
            &mut build_id,
        );
    }
    if (name.is_empty() || id.is_empty() || version_id.is_empty() || codename.is_empty())
        && let Some(c) = read_release(c"/etc/lsb-release")
    {
        any_read = true;
        parse_os_release_into(
            &c,
            &mut name,
            &mut version,
            &mut version_id,
            &mut codename,
            &mut id,
            &mut id_like,
            &mut variant,
            &mut build_id,
        );
    }
    if (name.is_empty() || id.is_empty())
        && let Some(c) = read_release(c"/usr/lib/os-release")
    {
        any_read = true;
        parse_os_release_into(
            &c,
            &mut name,
            &mut version,
            &mut version_id,
            &mut codename,
            &mut id,
            &mut id_like,
            &mut variant,
            &mut build_id,
        );
    }
    if !any_read {
        return None;
    }
    if version.is_empty() {
        version = version_id.clone();
    }

    let arch = utils::uname_machine().unwrap_or("unknown").to_string();

    let base = if version.is_empty() {
        name.clone()
    } else {
        format!("{} {}", name, version)
    };
    let display = if arch != "unknown" && !base.contains(&arch) {
        format!("{} [{}]", base, arch)
    } else {
        base
    };

    let mut vars = HashMap::with_capacity(12);
    vars.insert("n".into(), name.clone());
    vars.insert("name".into(), name);
    vars.insert("v".into(), version.clone());
    vars.insert("version".into(), version);
    vars.insert("a".into(), arch.clone());
    vars.insert("arch".into(), arch);
    vars.insert("id".into(), id);
    if !version_id.is_empty() {
        vars.insert("version_id".into(), version_id);
    }
    if !codename.is_empty() {
        vars.insert("codename".into(), codename);
    }
    if !id_like.is_empty() {
        vars.insert("id_like".into(), id_like);
    }
    if !variant.is_empty() {
        vars.insert("variant".into(), variant);
    }
    if !build_id.is_empty() {
        vars.insert("build_id".into(), build_id);
    }
    vars.insert("val".into(), display.clone());
    vars.insert("value".into(), display.clone());

    Some((display, vars))
}
