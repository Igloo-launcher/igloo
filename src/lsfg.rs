//! Lossless Scaling frame generation on Linux through lsfg-vk.

use std::path::{Path, PathBuf};

pub const LAYER: &str = "VK_LAYER_LS_frame_generation";
pub const MANIFEST: &str = "VkLayer_LS_frame_generation.launcher.json";
pub const ENABLE: &str = "LAUNCHER_LSFG";

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Host(PathBuf),
    Flatpak(PathBuf),
}

fn host_manifests() -> Vec<PathBuf> {
    let home = crate::paths::home();
    [
        home.join(".local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/etc/vulkan/implicit_layer.d"),
    ]
    .into_iter()
    .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
    .filter(|p| p.file_name().is_some_and(|n| n != MANIFEST))
    .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| t.contains(LAYER)))
    .collect()
}

pub fn find() -> Option<Source> {
    if let Some(m) = host_manifests().into_iter().next() {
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
    let layers: Vec<&serde_json::Value> = match v.get("layers").and_then(|l| l.as_array()) {
        Some(list) => list.iter().collect(),
        None => v.get("layer").into_iter().collect(),
    };
    layers
        .into_iter()
        .filter(|l| l.get("name").and_then(|n| n.as_str()) == Some(LAYER))
        .filter_map(|l| l.get("enable_environment").and_then(|e| e.as_object()))
        .flat_map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("1").to_string()))
        })
        .collect()
}

/// The shared library the layer loads. lsfg-vk only ships x86_64 builds, so a 32-bit
/// game cannot load it and frame generation is skipped there.
pub fn layer_lib(source: &Source) -> Option<PathBuf> {
    match source {
        Source::Flatpak(lib) => Some(lib.clone()),
        Source::Host(manifest) => {
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(manifest).ok()?).ok()?;
            let layers = std::iter::once(&v["layer"])
                .chain(v["layers"].as_array().into_iter().flatten());
            let lib = layers
                .filter(|l| l["name"].as_str() == Some(LAYER))
                .find_map(|l| l["library_path"].as_str())?;
            let lib = PathBuf::from(lib);
            Some(if lib.is_absolute() {
                lib
            } else {
                manifest.parent()?.join(lib)
            })
        }
    }
}

/// Whether the layer can load into a 32-bit game.
pub fn runs_in_32bit(source: &Source) -> bool {
    layer_lib(source).is_some_and(|l| crate::system::exe_is_32bit(&l))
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
            return Ok(host_enable_env(manifest));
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

pub fn env(
    o: &crate::settings::LsfgOpts,
    dll: &Path,
    enable: &[(String, String)],
) -> Vec<(String, String)> {
    let mut e = vec![
        ("LSFG_LEGACY".to_string(), "1".to_string()),
        ("LSFG_DLL_PATH".into(), dll.display().to_string()),
        ("LSFG_MULTIPLIER".into(), o.multiplier.clamp(2, 6).to_string()),
        ("LSFG_FLOW_SCALE".into(), format!("{:.2}", o.flow_scale.clamp(0.25, 1.0))),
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
}
