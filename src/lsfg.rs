//! Lossless Scaling frame generation on Linux through lsfg-vk.

use std::path::{Path, PathBuf};

pub const LAYER: &str = "VK_LAYER_LS_frame_generation";
/// lsfg-vk 2.0 renamed its layer. A multilib build adds a second, 32-bit layer called
/// `VK_LAYER_LSFGVK_frame_generation_x86`, so 2.0 layers are matched by this prefix.
pub const LAYER2: &str = "VK_LAYER_LSFGVK_frame_generation";
/// Set for every 2.0 launch: the layer then reads its profile from `LSFGVK_*` variables
/// instead of looking for one in its own conf.toml.
pub const ENV2: &str = "LSFGVK_ENV";
pub const MANIFEST: &str = "VkLayer_LS_frame_generation.launcher.json";
pub const ENABLE: &str = "LAUNCHER_LSFG";

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Host(PathBuf),
    Flatpak(PathBuf),
}

fn is_lsfg_layer(name: &str) -> bool {
    name == LAYER || name.starts_with(LAYER2)
}

fn layers_of(v: &serde_json::Value) -> Vec<&serde_json::Value> {
    match v.get("layers").and_then(|l| l.as_array()) {
        Some(list) => list.iter().collect(),
        None => v.get("layer").into_iter().collect(),
    }
}

fn host_dirs() -> Vec<PathBuf> {
    vec![
        crate::paths::home().join(".local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/etc/vulkan/implicit_layer.d"),
    ]
}

/// Every lsfg-vk manifest in `dirs`, 2.0 layers first, so a 2.0 install wins over an
/// old 1.x copy another launcher left behind.
fn manifests_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.file_name().is_some_and(|n| n != MANIFEST))
        .filter(|p| {
            std::fs::read_to_string(p).is_ok_and(|t| t.contains(LAYER) || t.contains(LAYER2))
        })
        .collect();
    found.sort_by_key(|p| !manifest_is_v2(p));
    found
}

fn manifest_is_v2(manifest: &Path) -> bool {
    std::fs::read_to_string(manifest).is_ok_and(|t| t.contains(LAYER2))
}

/// 1 for the original lsfg-vk, 2 for lsfg-vk 2.0 (new layer name, `LSFGVK_*` variables).
pub fn version(source: &Source) -> u8 {
    match source {
        Source::Host(m) if manifest_is_v2(m) => 2,
        _ => 1,
    }
}

pub fn find() -> Option<Source> {
    if let Some(m) = manifests_in(&host_dirs()).into_iter().next() {
        return Some(Source::Host(m));
    }
    let roots = [
        PathBuf::from("/var/lib/flatpak/runtime/org.freedesktop.Platform.VulkanLayer.lsfgvk/x86_64"),
        crate::paths::home().join(".local/share/flatpak/runtime/org.freedesktop.Platform.VulkanLayer.lsfgvk/x86_64"),
    ];
    let mut libs: Vec<PathBuf> = roots
        .iter()
        .flat_map(|r| {
            std::fs::read_dir(r)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path().join("active/files/lib/liblsfg-vk.so"))
        })
        .filter(|p| p.is_file())
        .collect();
    libs.sort();
    libs.pop().map(Source::Flatpak)
}

pub fn find_dll() -> Option<PathBuf> {
    let home = crate::paths::home();
    let mut libs = Vec::new();
    for root in [
        ".steam/root",
        ".steam/steam",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/data/Steam",
    ] {
        let root = home.join(root);
        libs.push(root.clone());
        if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            for line in text.lines() {
                let parts: Vec<&str> = line.split('"').collect();
                if parts.len() >= 4 && parts[1] == "path" {
                    libs.push(PathBuf::from(parts[3]));
                }
            }
        }
    }
    libs.into_iter()
        .map(|l| l.join("steamapps/common/Lossless Scaling/Lossless.dll"))
        .find(|p| p.is_file())
}

pub fn implicit_dir() -> PathBuf {
    crate::paths::home().join(".local/share/vulkan/implicit_layer.d")
}

/// The variables a host layer manifest asks for before the loader turns it on. An
/// implicit layer with `enable_environment` stays off without them, which is why frame
/// generation did nothing with a layer installed by another launcher.
pub fn host_enable_env(manifest: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    layers_of(&v)
        .into_iter()
        .filter(|l| l.get("name").and_then(|n| n.as_str()).is_some_and(is_lsfg_layer))
        .filter_map(|l| l.get("enable_environment").and_then(|e| e.as_object()))
        .flat_map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("1").to_string()))
        })
        .collect()
}

/// The libraries a manifest's lsfg layers load. A path with a folder in it is relative
/// to the manifest; a bare file name is looked up the way the loader does, in the system
/// library folders (32-bit ones included, for the multilib `.x86.so` layer).
fn manifest_libs(manifest: &Path) -> Vec<PathBuf> {
    let Some(v) = std::fs::read_to_string(manifest)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return Vec::new();
    };
    layers_of(&v)
        .into_iter()
        .filter(|l| l["name"].as_str().is_some_and(is_lsfg_layer))
        .filter_map(|l| l["library_path"].as_str())
        .filter_map(|lib| {
            let lib = PathBuf::from(lib);
            if lib.is_absolute() {
                Some(lib)
            } else if lib.components().count() > 1 {
                manifest.parent().map(|d| d.join(&lib))
            } else {
                [
                    "/usr/lib32",
                    "/usr/lib/i386-linux-gnu",
                    "/usr/lib",
                    "/usr/lib64",
                    "/usr/lib/x86_64-linux-gnu",
                    "/usr/local/lib",
                ]
                .iter()
                .map(|d| Path::new(d).join(&lib))
                .find(|p| p.is_file())
            }
        })
        .collect()
}

/// Whether the layer can load into a 32-bit game. lsfg-vk 1.x and the upstream 2.0
/// tarball are x86_64 only; a multilib 2.0 build (Arch's `lib32-lsfg-vk`) installs a
/// second manifest with a 32-bit library, which the Vulkan loader picks for 32-bit games.
pub fn runs_in_32bit(source: &Source) -> bool {
    match source {
        Source::Host(m) if manifest_is_v2(m) => has_32bit_lib(&manifests_in(&host_dirs())),
        Source::Host(m) => has_32bit_lib(std::slice::from_ref(m)),
        Source::Flatpak(lib) => crate::system::exe_is_32bit(lib),
    }
}

fn has_32bit_lib(manifests: &[PathBuf]) -> bool {
    manifests
        .iter()
        .flat_map(|m| manifest_libs(m))
        .any(|l| crate::system::exe_is_32bit(&l))
}

/// Gets the layer ready and returns the variables that switch it on for this launch.
pub fn prepare(
    source: &Source,
    dir: &Path,
    implicit: &Path,
) -> std::io::Result<Vec<(String, String)>> {
    let lib = match source {
        Source::Host(manifest) => {
            let _ = std::fs::remove_file(implicit.join(MANIFEST));
            let mut enable = host_enable_env(manifest);
            if manifest_is_v2(manifest) {
                enable.push((ENV2.into(), "1".into()));
            }
            return Ok(enable);
        }
        Source::Flatpak(lib) => lib,
    };
    std::fs::create_dir_all(dir)?;
    let copy = dir.join("liblsfg-vk.so");
    let same = std::fs::metadata(&copy).ok().map(|m| m.len())
        == std::fs::metadata(lib).ok().map(|m| m.len());
    if !same {
        let tmp = dir.join("liblsfg-vk.so.tmp");
        std::fs::copy(lib, &tmp)?;
        std::fs::rename(&tmp, &copy)?;
    }
    let manifest = serde_json::json!({
        "file_format_version": "1.0.0",
        "layer": {
            "name": LAYER,
            "type": "GLOBAL",
            "api_version": "1.4.313",
            "library_path": copy.display().to_string(),
            "implementation_version": "1",
            "description": "Lossless Scaling frame generation layer (lsfg-vk)",
            "functions": {
                "vkGetInstanceProcAddr": "layer_vkGetInstanceProcAddr",
                "vkGetDeviceProcAddr": "layer_vkGetDeviceProcAddr"
            },
            "enable_environment": { ENABLE: "1" },
            "disable_environment": { "DISABLE_LSFG": "1" }
        }
    });
    std::fs::create_dir_all(implicit)?;
    crate::paths::write_atomic(
        &implicit.join(MANIFEST),
        serde_json::to_string_pretty(&manifest)
            .unwrap_or_default()
            .as_bytes(),
    )?;
    Ok(vec![(ENABLE.into(), "1".into())])
}

/// The variables for this launch. `enable` comes from `prepare`; when it carries
/// `LSFGVK_ENV` the layer is 2.0, which reads `LSFGVK_*` names (and has no HDR switch).
pub fn env(
    o: &crate::settings::LsfgOpts,
    dll: &Path,
    enable: &[(String, String)],
) -> Vec<(String, String)> {
    let multiplier = o.multiplier.clamp(2, 6).to_string();
    let flow = format!("{:.2}", o.flow_scale.clamp(0.25, 1.0));
    if enable.iter().any(|(k, _)| k == ENV2) {
        let mut e = vec![
            ("LSFGVK_DLL_PATH".to_string(), dll.display().to_string()),
            ("LSFGVK_MULTIPLIER".into(), multiplier),
            ("LSFGVK_FLOW_SCALE".into(), flow),
        ];
        if o.performance {
            e.push(("LSFGVK_PERFORMANCE_MODE".into(), "1".into()));
        }
        e.extend(enable.iter().cloned());
        return e;
    }
    let mut e = vec![
        ("LSFG_LEGACY".to_string(), "1".to_string()),
        ("LSFG_DLL_PATH".into(), dll.display().to_string()),
        ("LSFG_MULTIPLIER".into(), multiplier),
        ("LSFG_FLOW_SCALE".into(), flow),
        (
            "LSFG_PERFORMANCE_MODE".into(),
            if o.performance { "1" } else { "0" }.into(),
        ),
        ("LSFG_HDR_MODE".into(), if o.hdr { "1" } else { "0" }.into()),
    ];
    e.extend(enable.iter().cloned());
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_layer_prepares_manifest_and_env() {
        let dir = std::env::temp_dir().join(format!("launcher-lsfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("liblsfg-vk.so.src");
        std::fs::write(&lib, b"ELF").unwrap();
        let d = dir.join("layer");
        let implicit = dir.join("implicit");
        let enable = prepare(&Source::Flatpak(lib), &d, &implicit).unwrap();
        assert_eq!(enable, vec![(ENABLE.to_string(), "1".to_string())]);
        assert!(implicit.join(MANIFEST).is_file());
        let o = crate::settings::LsfgOpts {
            on: true,
            multiplier: 2,
            flow_scale: 0.75,
            performance: true,
            hdr: false,
        };
        let e = env(&o, Path::new("/s/Lossless.dll"), &enable);
        assert!(e.iter().any(|(k, v)| k == "LSFG_MULTIPLIER" && v == "2"));
        assert!(e.iter().any(|(k, v)| k == ENABLE && v == "1"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn host_layer_is_switched_on_with_its_own_variable() {
        let dir = std::env::temp_dir().join(format!("launcher-lsfg-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = dir.join("VkLayer_LS_frame_generation.other.json");
        std::fs::write(
            &m,
            r#"{"file_format_version":"1.0.0","layer":{"name":"VK_LAYER_LS_frame_generation",
               "enable_environment":{"NOIR_LSFG":"1"},"disable_environment":{"DISABLE_LSFG":"1"}}}"#,
        )
        .unwrap();
        let enable = prepare(&Source::Host(m), &dir.join("layer"), &dir.join("implicit")).unwrap();
        assert_eq!(enable, vec![("NOIR_LSFG".to_string(), "1".to_string())]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Minimal ELF header: class byte 1 = 32-bit, 2 = 64-bit.
    fn elf(class: u8) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = class;
        b
    }

    #[test]
    fn lsfg_vk_2_is_found_first_and_gets_its_own_variables() {
        let dir = std::env::temp_dir().join(format!("launcher-lsfg2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let layers = dir.join("implicit_layer.d");
        let lib = dir.join("lib");
        std::fs::create_dir_all(&layers).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("liblsfg-vk.so"), elf(2)).unwrap();
        std::fs::write(lib.join("liblsfg-vk-layer.so"), elf(2)).unwrap();
        std::fs::write(lib.join("liblsfg-vk-layer.x86.so"), elf(1)).unwrap();
        std::fs::write(
            layers.join("VkLayer_LS_frame_generation.old.json"),
            r#"{"layer":{"name":"VK_LAYER_LS_frame_generation","library_path":"../lib/liblsfg-vk.so",
               "enable_environment":{"OLD_LSFG":"1"}}}"#,
        )
        .unwrap();
        let v2 = layers.join("VkLayer_LSFGVK_frame_generation.json");
        std::fs::write(
            &v2,
            r#"{"layer":{"name":"VK_LAYER_LSFGVK_frame_generation","type":"GLOBAL",
               "library_path":"../lib/liblsfg-vk-layer.so","disable_environment":{"DISABLE_LSFGVK":"1"}}}"#,
        )
        .unwrap();

        let found = manifests_in(std::slice::from_ref(&layers));
        assert_eq!(found.first(), Some(&v2), "2.0 wins over the 1.x copy");
        assert_eq!(version(&Source::Host(v2.clone())), 2);
        assert!(!has_32bit_lib(&found), "upstream 2.0 is 64-bit only");

        std::fs::write(
            layers.join("VkLayer_LSFGVK_frame_generation.x86.json"),
            r#"{"layer":{"name":"VK_LAYER_LSFGVK_frame_generation_x86",
               "library_path":"../lib/liblsfg-vk-layer.x86.so"}}"#,
        )
        .unwrap();
        assert!(
            has_32bit_lib(&manifests_in(std::slice::from_ref(&layers))),
            "a multilib build reaches 32-bit games"
        );

        let enable = prepare(&Source::Host(v2), &dir.join("layer"), &dir.join("implicit")).unwrap();
        assert_eq!(enable, vec![(ENV2.to_string(), "1".to_string())]);
        let o = crate::settings::LsfgOpts {
            on: true,
            multiplier: 2,
            flow_scale: 0.65,
            performance: true,
            hdr: false,
        };
        let e = env(&o, Path::new("/s/Lossless.dll"), &enable);
        let get = |k: &str| e.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("LSFGVK_MULTIPLIER"), Some("2"));
        assert_eq!(get("LSFGVK_FLOW_SCALE"), Some("0.65"));
        assert_eq!(get("LSFGVK_PERFORMANCE_MODE"), Some("1"));
        assert_eq!(get("LSFGVK_DLL_PATH"), Some("/s/Lossless.dll"));
        assert_eq!(get(ENV2), Some("1"));
        assert!(e.iter().all(|(k, _)| !k.starts_with("LSFG_")), "no 1.x names");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
