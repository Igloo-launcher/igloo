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

pub fn prepare(source: &Source, dir: &Path, implicit: &Path) -> std::io::Result<bool> {
    let lib = match source {
        Source::Host(_) => {
            let _ = std::fs::remove_file(implicit.join(MANIFEST));
            return Ok(false);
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
    Ok(true)
}

pub fn env(o: &crate::settings::LsfgOpts, dll: &Path, need_enable: bool) -> Vec<(String, String)> {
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
    if need_enable {
        e.push((ENABLE.into(), "1".into()));
    }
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
        assert!(prepare(&Source::Flatpak(lib), &d, &implicit).unwrap());
        assert!(implicit.join(MANIFEST).is_file());
        let o = crate::settings::LsfgOpts {
            on: true,
            multiplier: 2,
            flow_scale: 0.75,
            performance: true,
            hdr: false,
        };
        let e = env(&o, Path::new("/s/Lossless.dll"), true);
        assert!(e.iter().any(|(k, v)| k == "LSFG_MULTIPLIER" && v == "2"));
        assert!(e.iter().any(|(k, v)| k == ENABLE && v == "1"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
