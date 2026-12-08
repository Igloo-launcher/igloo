//! Hardware-aware automatic tuning and smart FPS-cap math.

use crate::settings::{Game, PerfOpts, Settings};
use crate::system::SystemInfo;

/// Computes the effective FPS limit in frames per second.
///
/// When `lsfg-vk` is enabled with multiplier `M`, capping the base render framerate to
/// `(refresh_hz - headroom) / M` prevents framegen starvation and pacing stutter.
pub fn effective_fps_cap(perf: &PerfOpts, refresh_hz: u32, vrr: bool) -> Option<u32> {
    if perf.fps_cap > 0 {
        return Some(perf.fps_cap);
    }
    if !perf.smart_fps_cap {
        return None;
    }
    let hz = refresh_hz.max(30);
    if perf.lsfg.on {
        let mult = perf.lsfg.multiplier.clamp(2, 6);
        let target = if vrr { hz.saturating_sub(2) } else { hz };
        Some((target / mult).max(20))
    } else if vrr {
        Some(hz.saturating_sub(3).max(30))
    } else {
        Some(hz)
    }
}

/// Builds hardware-recommended performance defaults for this PC.
pub fn recommended_perf(sys: &SystemInfo, s: &Settings) -> PerfOpts {
    let low_vram = sys.is_low_vram();
    let nv = sys.is_nvidia();
    let amd = sys.is_amd();
    let has_lsfg = crate::lsfg::find().is_some() && crate::lsfg::find_dll().is_some();

    let mut p = PerfOpts {
        ntsync: sys.ntsync,
        esync_fsync: !sys.ntsync,
        gamemode: sys.has_gamemode,
        mangohud: false,
        shader_cache: true,
        nvapi: nv,
        radv_gpl: amd,
        low_vram_guard: low_vram,
        smart_fps_cap: true,
        fps_cap: 0,
        optiscaler: false,
        optiscaler_proxy: crate::optiscaler::ProxyDll::Dxgi,
        lsfg: crate::settings::LsfgOpts {
            on: false,
            multiplier: 2,
            flow_scale: if low_vram { 0.65 } else { 0.80 },
            performance: low_vram,
            hdr: false,
        },
        hardware_tuned: true,
    };

    // If the GPU does not have DLSS Frame Generation (e.g. GTX 1660) and lsfg-vk is ready on
    // a > 60 Hz panel, keep lsfg-vk pre-configured at 2x performance flow scale so enabling it
    // is 1 click, while leaving it off by default so baseline latency stays crisp.
    let hz = s.effective_hz(sys);
    if has_lsfg && !sys.supports_dlss_framegen() && hz >= 100 {
        p.lsfg.multiplier = 2;
    }
    p
}

/// Applies hardware-recommended defaults to a game and logs a concise explanation.
pub fn apply_recommended(game: &mut Game, sys: &SystemInfo, s: &Settings) {
    game.perf = recommended_perf(sys, s);
}

/// Human-readable summary of why these settings fit the detected hardware.
pub fn summary(sys: &SystemInfo, s: &Settings) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(gpu) = sys.main_gpu() {
        let vram = gpu
            .vram_gb
            .map(|v| format!(" ({v:.0} GB VRAM)"))
            .unwrap_or_default();
        if sys.is_nvidia() {
            if sys.supports_dlss_framegen() {
                notes.push(format!(
                    "{}{vram}: NVAPI + DLSS/DLSS-FG enabled, shader disk cache enabled.",
                    crate::system::short_hw_name(&gpu.name)
                ));
            } else {
                notes.push(format!(
                    "{}{vram}: NVAPI + DLSS enabled (no RTX 40+ DLSS-FG; lsfg-vk ready for FG).",
                    crate::system::short_hw_name(&gpu.name)
                ));
            }
        } else if sys.is_amd() {
            notes.push(format!(
                "{}{vram}: RADV GPL shader compilation enabled.",
                crate::system::short_hw_name(&gpu.name)
            ));
        }
        if sys.is_low_vram() {
            notes.push("VRAM <= 8 GB: low-VRAM DXVK/VKD3D memory guard & lower lsfg flow scale.".into());
        }
    }
    if sys.ntsync {
        notes.push("/dev/ntsync detected: Proton ntsync enabled (lowest Wine sync overhead).".into());
    } else {
        notes.push("/dev/ntsync absent: Proton fsync/esync fallback enabled.".into());
    }
    let hz = s.effective_hz(sys);
    let vrr = if s.vrr { "VRR" } else { "fixed" };
    notes.push(format!(
        "Display {hz} Hz ({vrr}): smart FPS cap prevents pacing stutter."
    ));
    notes
}

/// Fits the options to a 32-bit game. lsfg-vk ships only a 64-bit layer, and MangoHud
/// needs its own 32-bit library, so without them those options are switched off for
/// this launch (the cap then goes through DXVK, the counter through DXVK's HUD).
/// Returns one line per change so the log and the UI can say why.
pub fn adapt_32bit(game: &mut Game, sys: &mut SystemInfo) -> Vec<String> {
    let mut notes = Vec::new();
    // Even with a 32-bit lsfg-vk layer installed, frame generation cannot reliably
    // take over a 32-bit game's swapchain (GTA IV black-screens), so it is always off.
    if game.perf.lsfg.on {
        game.perf.lsfg.on = false;
        notes.push(
            "32-bit game: lsfg-vk frame generation is off (it does not work in 32-bit games)."
                .to_string(),
        );
    }
    if sys.has_mangohud && !sys.has_mangohud32 {
        sys.has_mangohud = false;
        if game.perf.mangohud {
            notes.push(if game.native {
                "32-bit game: MangoHud has no 32-bit library here, so no FPS counter.".to_string()
            } else {
                "32-bit game: MangoHud has no 32-bit library here, so DXVK's own counter is shown (top-left)."
                    .to_string()
            });
        }
    }
    notes
}

/// Whether the launch has to go through MangoHud: for the counter, or as the frame
/// limiter when a cap applies.
pub fn uses_mangohud(game: &Game, sys: &SystemInfo, s: &Settings) -> bool {
    sys.has_mangohud
        && (game.perf.mangohud || effective_fps_cap(&game.perf, s.effective_hz(sys), s.vrr).is_some())
}

/// Produces the environment variables for `game` given `sys` and `s`.
pub fn build_env(
    game: &Game,
    sys: &SystemInfo,
    s: &Settings,
    lsfg_enable: &[(String, String)],
    lsfg_dll: Option<&std::path::Path>,
) -> Vec<(String, String)> {
    let mut env = Vec::new();
    let p = &game.perf;

    if p.ntsync && sys.ntsync {
        env.push(("PROTON_USE_NTSYNC".into(), "1".into()));
    } else if p.esync_fsync {
        env.push(("PROTON_NO_FSYNC".into(), "0".into()));
        env.push(("PROTON_NO_ESYNC".into(), "0".into()));
    } else {
        // Proton turns fsync and esync on by itself, so switching the option off has to
        // say so; leaving the variables out kept them on.
        env.push(("PROTON_NO_FSYNC".into(), "1".into()));
        env.push(("PROTON_NO_ESYNC".into(), "1".into()));
    }

    if p.shader_cache {
        env.push(("__GL_SHADER_DISK_CACHE".into(), "1".into()));
        env.push(("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP".into(), "1".into()));
        env.push(("MESA_SHADER_CACHE_MAX_SIZE".into(), "12G".into()));
    }

    if p.nvapi {
        env.push(("PROTON_ENABLE_NVAPI".into(), "1".into()));
        env.push(("DXVK_NVAPI_ALLOW_OTHER_GPU".into(), "0".into()));
        env.push(("__GL_THREADED_OPTIMIZATIONS".into(), "1".into()));
    }

    if p.radv_gpl {
        env.push(("AMD_VULKAN_ICD".into(), "RADV".into()));
        env.push(("RADV_PERFTEST".into(), "gpl".into()));
    }

    if p.low_vram_guard {
        if let Some(vram_gb) = sys.vram_gb() {
            // Reserve ~512 MiB for desktop compositor/Steam so 6-8 GB cards don't thrash to system RAM.
            let budget_mb = ((vram_gb * 1024.0) as u32).saturating_sub(512).max(2048);
            env.push((
                "DXVK_CONFIG".into(),
                format!("dxgi.maxDeviceMemory = {budget_mb}; dxgi.maxSharedMemory = 1024"),
            ));
            env.push(("VKD3D_CONFIG".into(), "no_upload_hvv".into()));
        }
    }

    let hz = s.effective_hz(sys);
    // One MangoHud config for the whole overlay: frame rate alone, in the corner the user
    // picked, with no panel behind it, so it reads like Steam's own counter.
    // DXVK_FRAME_RATE only reaches Direct3D 9-11 games, so a native, OpenGL, Vulkan or
    // Direct3D 12 game ignored the cap. MangoHud's limiter hooks every one of them, so it
    // does the capping whenever it is installed, hidden when the counter is off.
    let cap = effective_fps_cap(p, hz, s.vrr);
    let mut hud: Vec<String> = Vec::new();
    if p.mangohud && sys.has_mangohud {
        hud.push("fps_only".into());
        hud.push("background_alpha=0".into());
        hud.push(format!("position={}", s.fps_position.mangohud()));
    } else if cap.is_some() && sys.has_mangohud {
        hud.push("no_display".into());
    }
    if let Some(cap) = cap {
        if sys.has_mangohud {
            hud.push(format!("fps_limit={cap}"));
        } else {
            env.push(("DXVK_FRAME_RATE".into(), cap.to_string()));
        }
    }
    if !hud.is_empty() {
        env.push(("MANGOHUD_CONFIG".into(), hud.join(",")));
    }
    // No MangoHud that can hook this game (e.g. a 32-bit game on a distro without a
    // 32-bit MangoHud): DXVK's own HUD still shows the frame rate for Direct3D 9-11.
    if p.mangohud && !sys.has_mangohud && !game.native {
        env.push(("DXVK_HUD".into(), "fps".into()));
    }

    if p.lsfg.on {
        if let Some(dll) = lsfg_dll {
            env.extend(crate::lsfg::env(&p.lsfg, dll, lsfg_enable));
        }
    }

    if p.optiscaler && !game.native {
        let mut overrides = crate::optiscaler::dll_override(p.optiscaler_proxy);
        if p.nvapi {
            overrides.push_str(";nvapi,nvapi64=n");
        }
        env.push(("WINEDLLOVERRIDES".into(), overrides));
    }

    // User's custom KEY=VALUE lines override earlier defaults.
    for line in game.env_lines.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if k.is_empty() {
                continue;
            }
            // A user's own DLL overrides join OptiScaler's instead of replacing them,
            // otherwise the proxy DLL would silently stop loading.
            if k == "WINEDLLOVERRIDES" {
                if let Some(slot) = env.iter_mut().find(|(ek, _)| ek == k) {
                    slot.1 = format!("{};{v}", slot.1);
                    continue;
                }
            }
            env.push((k.to_string(), v.to_string()));
        }
    }

    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::Gpu;

    #[test]
    fn smart_fps_cap_divides_refresh_rate_for_lsfg() {
        let mut p = PerfOpts::default();
        p.smart_fps_cap = true;
        p.lsfg.on = true;
        p.lsfg.multiplier = 2;
        assert_eq!(effective_fps_cap(&p, 144, true), Some(71));
        assert_eq!(effective_fps_cap(&p, 120, false), Some(60));
        p.lsfg.multiplier = 3;
        assert_eq!(effective_fps_cap(&p, 144, false), Some(48));
        p.fps_cap = 45;
        assert_eq!(effective_fps_cap(&p, 144, false), Some(45));
    }

    #[test]
    fn fps_counter_is_one_number_in_the_chosen_corner() {
        let mut sys = sys_with("NVIDIA GeForce GTX 1660", "NVIDIA", 6.0, true);
        sys.has_mangohud = true;
        let s = Settings::default();
        let mut p = PerfOpts::default();
        p.mangohud = true;
        let env = build_env(&Game { perf: p.clone(), ..Game::default() }, &sys, &s, &[], None);
        let hud = env
            .iter()
            .find(|(k, _)| k == "MANGOHUD_CONFIG")
            .map(|(_, v)| v.clone())
            .expect("a MangoHud config is handed over");
        assert!(hud.starts_with("fps_only"), "only the frame rate: {hud}");
        assert!(hud.contains("position=top-left"), "default corner: {hud}");
        assert!(hud.contains("background_alpha=0"), "no panel behind it: {hud}");

        let mut moved = s.clone();
        moved.fps_position = crate::settings::FpsCorner::BottomRight;
        let env = build_env(&Game { perf: p, ..Game::default() }, &sys, &moved, &[], None);
        let hud = env.iter().find(|(k, _)| k == "MANGOHUD_CONFIG").unwrap().1.clone();
        assert!(hud.contains("position=bottom-right"), "moved corner: {hud}");

        // With the counter off no counter is drawn; a cap may still use the limiter.
        let off = Game::default();
        let env = build_env(&off, &sys, &s, &[], None);
        assert!(env
            .iter()
            .filter(|(k, _)| k == "MANGOHUD_CONFIG")
            .all(|(_, v)| v.starts_with("no_display") && !v.contains("fps_only")));
    }

    #[test]
    fn a_32bit_game_drops_what_cannot_load_and_falls_back_to_dxvk() {
        let mut sys = sys_with("NVIDIA GeForce RTX 3050", "NVIDIA", 6.0, true);
        sys.has_mangohud = true;
        sys.has_mangohud32 = false;
        sys.refresh_hz = Some(120);
        let s = Settings { vrr: false, ..Settings::default() };
        let mut game = Game::default();
        game.perf.mangohud = true;
        game.perf.smart_fps_cap = true;
        game.perf.lsfg.on = true;
        game.perf.lsfg.multiplier = 2;
        let notes = adapt_32bit(&mut game, &mut sys);
        assert_eq!(notes.len(), 2);
        assert!(!game.perf.lsfg.on);
        assert!(!uses_mangohud(&game, &sys, &s));
        let env = build_env(&game, &sys, &s, &[], None);
        // The cap is no longer halved for frame generation, and DXVK does it.
        assert!(env.iter().any(|(k, v)| k == "DXVK_FRAME_RATE" && v == "120"));
        assert!(env.iter().any(|(k, v)| k == "DXVK_HUD" && v == "fps"));
        assert!(env.iter().all(|(k, _)| k != "MANGOHUD_CONFIG"));
        // With a 32-bit MangoHud nothing changes.
        let mut sys = sys_with("NVIDIA GeForce RTX 3050", "NVIDIA", 6.0, true);
        sys.has_mangohud = true;
        sys.has_mangohud32 = true;
        let mut g2 = Game::default();
        g2.perf.mangohud = true;
        assert!(adapt_32bit(&mut g2, &mut sys).is_empty());
        assert!(sys.has_mangohud);
    }

    #[test]
    fn fps_cap_goes_through_mangohud_when_it_is_installed() {
        let mut sys = sys_with("NVIDIA GeForce GTX 1660", "NVIDIA", 6.0, true);
        let s = Settings::default();
        let mut p = PerfOpts::default();
        p.fps_cap = 45;
        let game = Game { perf: p, native: true, ..Game::default() };
        // Without MangoHud only DXVK can cap.
        let env = build_env(&game, &sys, &s, &[], None);
        assert!(env.iter().any(|(k, v)| k == "DXVK_FRAME_RATE" && v == "45"));
        assert!(!uses_mangohud(&game, &sys, &s));
        // With it the limiter works for every API, and stays invisible.
        sys.has_mangohud = true;
        let env = build_env(&game, &sys, &s, &[], None);
        let hud = env.iter().find(|(k, _)| k == "MANGOHUD_CONFIG").unwrap().1.clone();
        assert_eq!(hud, "no_display,fps_limit=45");
        assert!(env.iter().all(|(k, _)| k != "DXVK_FRAME_RATE"));
        assert!(uses_mangohud(&game, &sys, &s));
    }

    #[test]
    fn fsync_off_is_really_off_and_user_overrides_join_optiscaler() {
        let sys = sys_with("NVIDIA GeForce GTX 1660", "NVIDIA", 6.0, false);
        let s = Settings::default();
        let mut p = PerfOpts::default();
        p.ntsync = false;
        p.esync_fsync = false;
        p.optiscaler = true;
        let game = Game {
            perf: p,
            env_lines: "WINEDLLOVERRIDES=d3d11=n,b".into(),
            ..Game::default()
        };
        let env = build_env(&game, &sys, &s, &[], None);
        assert!(env.iter().any(|(k, v)| k == "PROTON_NO_FSYNC" && v == "1"));
        assert!(env.iter().any(|(k, v)| k == "PROTON_NO_ESYNC" && v == "1"));
        let o: Vec<_> = env.iter().filter(|(k, _)| k == "WINEDLLOVERRIDES").collect();
        assert_eq!(o.len(), 1);
        assert!(o[0].1.ends_with(";d3d11=n,b") && o[0].1.len() > ";d3d11=n,b".len(), "{}", o[0].1);
    }

    #[test]
    fn low_vram_nvidia_gets_nvapi_ntsync_and_vram_guard() {
        let sys = SystemInfo {
            gpus: vec![Gpu {
                name: "NVIDIA GeForce GTX 1660".into(),
                vendor: "NVIDIA",
                vram_gb: Some(6.0),
            }],
            ram_gb: Some(31.0),
            cpu: Some("AMD Ryzen 5 3600".into()),
            cores: Some(12),
            ntsync: true,
            refresh_hz: Some(144),
            has_gamemode: true,
            has_mangohud: true,
            has_mangohud32: true,
            has_umu: true,
            net_backend: Some(crate::net::NetBackend::Bwrap),
        };
        let s = Settings::default();
        let p = recommended_perf(&sys, &s);
        assert!(p.ntsync);
        assert!(p.nvapi);
        assert!(p.low_vram_guard);
        assert!(p.gamemode);
        assert!((p.lsfg.flow_scale - 0.65).abs() < 0.01);
    }

    fn sys_with(gpu: &str, vendor: &'static str, vram: f64, ntsync: bool) -> SystemInfo {
        SystemInfo {
            gpus: vec![Gpu {
                name: gpu.into(),
                vendor,
                vram_gb: Some(vram),
            }],
            ram_gb: Some(16.0),
            cpu: Some("Generic CPU".into()),
            cores: Some(8),
            ntsync,
            refresh_hz: Some(60),
            has_gamemode: false,
            has_mangohud: false,
            has_mangohud32: false,
            has_umu: false,
            net_backend: None,
        }
    }

    #[test]
    fn recommendations_adapt_across_diverse_specs() {
        let s = Settings::default();

        // AMD high-VRAM, no ntsync: RADV GPL on, NVAPI off, no low-VRAM guard, fsync/esync fallback.
        let amd = sys_with("AMD Radeon RX 7900 XTX", "AMD", 24.0, false);
        let p = recommended_perf(&amd, &s);
        assert!(p.radv_gpl && !p.nvapi, "AMD: RADV GPL, no NVAPI");
        assert!(!p.low_vram_guard, "24 GB is not low-VRAM");
        assert!(!p.ntsync && p.esync_fsync, "no /dev/ntsync -> fsync/esync");
        let env = build_env(&Game { perf: p, ..Game::default() }, &amd, &s, &[], None);
        assert!(env.iter().any(|(k, v)| k == "RADV_PERFTEST" && v == "gpl"));
        assert!(env.iter().all(|(k, _)| k != "PROTON_ENABLE_NVAPI"));
        assert!(env.iter().all(|(k, _)| k != "DXVK_CONFIG"), "no VRAM guard on 24 GB");

        // Intel iGPU: neither NVAPI nor RADV, shader cache still on, no VRAM guard.
        let intel = sys_with("Intel UHD Graphics 730", "Intel", 0.0, false);
        let p = recommended_perf(&intel, &s);
        assert!(!p.nvapi && !p.radv_gpl, "Intel: no vendor GPU flags");
        assert!(p.shader_cache, "shader cache is universal");
        let env = build_env(&Game { perf: p, ..Game::default() }, &intel, &s, &[], None);
        assert!(env.iter().any(|(k, _)| k == "__GL_SHADER_DISK_CACHE"));

        // High-end NVIDIA with ntsync: NVAPI on, DLSS-FG capable, ntsync preferred, no VRAM guard.
        let nv = sys_with("NVIDIA GeForce RTX 4090", "NVIDIA", 24.0, true);
        assert!(nv.supports_dlss_framegen(), "RTX 4090 has DLSS-FG");
        let p = recommended_perf(&nv, &s);
        assert!(p.nvapi && p.ntsync && !p.low_vram_guard);
        let env = build_env(&Game { perf: p, ..Game::default() }, &nv, &s, &[], None);
        assert!(env.iter().any(|(k, v)| k == "PROTON_USE_NTSYNC" && v == "1"));
        assert!(env.iter().any(|(k, _)| k == "PROTON_ENABLE_NVAPI"));
    }
    #[test]
    #[ignore]
    fn dump_recommendations_for_this_machine() {
        let sys = crate::system::SystemInfo::detect();
        let s = Settings::default();
        let p = recommended_perf(&sys, &s);
        println!(
            "hardware: {:?} | ntsync={} | gamemode={} | {} Hz",
            sys.gpus.iter().map(|g| g.name.clone()).collect::<Vec<_>>(),
            sys.ntsync,
            sys.has_gamemode,
            s.effective_hz(&sys)
        );
        println!("recommended: ntsync={} esync_fsync={} gamemode={} shader_cache={} nvapi={} radv_gpl={} low_vram_guard={} smart_cap={}",
            p.ntsync, p.esync_fsync, p.gamemode, p.shader_cache, p.nvapi, p.radv_gpl, p.low_vram_guard, p.smart_fps_cap);
        let env = build_env(&Game { perf: p, ..Game::default() }, &sys, &s, &[], None);
        for (k, v) in env {
            println!("  {k}={v}");
        }
    }

}
