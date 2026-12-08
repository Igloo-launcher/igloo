//! Hardware & Linux capability detection: GPUs, VRAM, CPU, RAM, /dev/ntsync, refresh rate,
//! and available runtime tools (umu-run, gamemoderun, mangohud, bwrap/firejail/unshare).

use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub vendor: &'static str,
    pub vram_gb: Option<f64>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub gpus: Vec<Gpu>,
    pub ram_gb: Option<f64>,
    pub cpu: Option<String>,
    pub cores: Option<usize>,
    pub ntsync: bool,
    pub refresh_hz: Option<u32>,
    pub has_gamemode: bool,
    pub has_mangohud: bool,
    /// MangoHud has a 32-bit library too, so it can hook 32-bit games.
    pub has_mangohud32: bool,
    pub has_umu: bool,
    pub net_backend: Option<crate::net::NetBackend>,
}

impl SystemInfo {
    pub fn detect() -> SystemInfo {
        let mut gpus = lspci_gpus();
        nvidia_vram(&mut gpus);
        amd_vram(&mut gpus);
        SystemInfo {
            gpus,
            ram_gb: ram_gb(),
            cpu: cpu_name(),
            cores: std::thread::available_parallelism().ok().map(|n| n.get()),
            ntsync: Path::new("/dev/ntsync").exists(),
            refresh_hz: detect_refresh_hz(),
            has_gamemode: crate::runner::which("gamemoderun").is_some(),
            has_mangohud: crate::runner::which("mangohud").is_some(),
            has_mangohud32: has_mangohud32(),
            has_umu: crate::runner::umu_run().is_some(),
            net_backend: crate::net::detect_backend(),
        }
    }

    pub fn main_gpu(&self) -> Option<&Gpu> {
        self.gpus
            .iter()
            .max_by_key(|g| (g.vendor != "Intel", (g.vram_gb.unwrap_or(0.0) * 10.0) as u64))
    }

    pub fn vram_gb(&self) -> Option<f64> {
        self.gpus.iter().filter_map(|g| g.vram_gb).reduce(f64::max)
    }

    pub fn supports_dlss_framegen(&self) -> bool {
        self.main_gpu()
            .is_some_and(|g| g.vendor == "NVIDIA" && rtx_series(&g.name).is_some_and(|n| n >= 4000))
    }

    pub fn is_low_vram(&self) -> bool {
        self.vram_gb().is_some_and(|v| v > 0.0 && v <= 8.0)
    }

    pub fn is_nvidia(&self) -> bool {
        self.main_gpu().is_some_and(|g| g.vendor == "NVIDIA")
    }

    pub fn is_amd(&self) -> bool {
        self.main_gpu().is_some_and(|g| g.vendor == "AMD")
    }
}

fn rtx_series(name: &str) -> Option<u32> {
    let after = name.split("RTX").nth(1)?;
    after
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| s.len() == 4)
        .and_then(|s| s.parse().ok())
}

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn vendor_of(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.contains("nvidia") || l.contains("geforce") || l.contains("rtx") {
        "NVIDIA"
    } else if l.contains("amd")
        || l.contains("radeon")
        || l.contains("advanced micro devices")
        || l.contains("ati ")
    {
        "AMD"
    } else if l.contains("intel") {
        "Intel"
    } else {
        "Other"
    }
}

fn lspci_gpus() -> Vec<Gpu> {
    let Some(text) = output("lspci", &["-mm"]) else {
        return Vec::new();
    };
    parse_lspci(&text)
}

pub fn parse_lspci(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('"').collect();
            let class = fields.get(1)?;
            if !(class.contains("VGA") || class.contains("3D") || class.contains("Display")) {
                return None;
            }
            let vendor_text = fields.get(3).copied().unwrap_or("");
            let device = fields.get(5).copied().unwrap_or("");
            let vendor = vendor_of(vendor_text);
            let short = device
                .split_once('[')
                .and_then(|(_, r)| r.split_once(']'))
                .map(|(n, _)| n)
                .unwrap_or(device);
            let name = match vendor {
                "Other" => format!("{vendor_text} {short}"),
                v => format!("{v} {short}"),
            };
            Some(Gpu {
                name: name.trim().to_string(),
                vendor,
                vram_gb: None,
            })
        })
        .collect()
}

fn nvidia_vram(gpus: &mut Vec<Gpu>) {
    if !gpus.iter().any(|g| g.vendor == "NVIDIA") {
        return;
    }
    let Some(text) = output(
        "nvidia-smi",
        &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
    ) else {
        return;
    };
    let mut nv = gpus.iter_mut().filter(|g| g.vendor == "NVIDIA");
    for line in text.lines() {
        let Some((name, mib)) = line.rsplit_once(',') else {
            continue;
        };
        let Some(g) = nv.next() else {
            break;
        };
        g.name = name.trim().to_string();
        g.vram_gb = mib.trim().parse::<f64>().ok().map(|m| (m / 1024.0).round());
    }
}

fn amd_vram(gpus: &mut [Gpu]) {
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else {
        return;
    };
    let mut sizes: Vec<f64> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("card") && !n.contains('-')
        })
        .filter_map(|e| std::fs::read_to_string(e.path().join("device/mem_info_vram_total")).ok())
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .map(|b| (b / 1073741824.0).round())
        .filter(|gb| *gb >= 1.0)
        .collect();
    sizes.sort_by(|a, b| b.total_cmp(a));
    let mut it = sizes.into_iter();
    for g in gpus
        .iter_mut()
        .filter(|g| g.vendor == "AMD" && g.vram_gb.is_none())
    {
        g.vram_gb = it.next();
    }
}

fn ram_gb() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: f64 = text
        .lines()
        .find(|l| l.starts_with("MemTotal:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((kb / 1048576.0).round())
}

fn cpu_name() -> Option<String> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn detect_refresh_hz() -> Option<u32> {
    if let Some(text) = output("xrandr", &["--current"]) {
        if let Some(hz) = parse_xrandr_hz(&text) {
            return Some(hz);
        }
    }
    // xrandr is not everywhere (Flatpak runtimes, minimal installs); the kernel
    // publishes every connected display's EDID under /sys, whose preferred
    // detailed timing carries the real refresh rate.
    edid_refresh_hz()
}

/// Highest refresh rate advertised by any connected display's EDID.
pub fn edid_refresh_hz() -> Option<u32> {
    let dir = std::fs::read_dir("/sys/class/drm").ok()?;
    let mut best = None;
    for entry in dir.flatten() {
        let path = entry.path();
        let connected = std::fs::read_to_string(path.join("status"))
            .map(|s| s.trim() == "connected")
            .unwrap_or(false);
        if !connected {
            continue;
        }
        if let Ok(bytes) = std::fs::read(path.join("edid")) {
            if let Some(hz) = parse_edid_hz(&bytes) {
                best = best.max(Some(hz));
            }
        }
    }
    best
}

/// Refresh rate from an EDID's detailed timing descriptors: the 18-byte blocks
/// at offsets 54/72/90/108 of the base block, plus the detailed timings inside
/// CTA-861 extension blocks (where the >60 Hz HDMI modes live). Pixel clock in
/// 10 kHz units over the total horizontal x vertical scan size.
pub fn parse_edid_hz(edid: &[u8]) -> Option<u32> {
    let mut best = parse_edid_base_hz(edid);
    if edid.len() >= 127 {
        let blocks = edid[126] as usize;
        if blocks > 0 && edid.len() >= 128 {
            for block in 0..blocks {
                let base = 128 + block * 128;
                if base + 128 > edid.len() {
                    break;
                }
                let blk = &edid[base..base + 128];
                // Tag 0x02 is the CTA-861 extension; byte 2 points at where its
                // trailing detailed timing descriptors start.
                if blk[0] != 0x02 || blk[2] < 4 {
                    continue;
                }
                let mut at = base + blk[2] as usize;
                while at + 18 <= base + 128 {
                    if let Some(hz) = parse_edid_dtd(&edid[at..at + 18]) {
                        best = best.max(Some(hz));
                    }
                    at += 18;
                }
            }
        }
    }
    best
}

fn parse_edid_base_hz(edid: &[u8]) -> Option<u32> {
    let mut best = None;
    for base in [54usize, 72, 90, 108] {
        if base + 18 > edid.len() {
            break;
        }
        if let Some(hz) = parse_edid_dtd(&edid[base..base + 18]) {
            best = best.max(Some(hz));
        }
    }
    best
}

/// One 18-byte detailed timing descriptor.
fn parse_edid_dtd(d: &[u8]) -> Option<u32> {
    // A descriptor that is all zero is unused; clock 0 marks the text
    // descriptors (name/range limits), which carry no refresh.
    if d.len() < 18 || d.iter().all(|&b| b == 0) || (d[0] == 0 && d[1] == 0) {
        return None;
    }
    let hactive = ((u32::from(d[4] >> 4)) << 8) | u32::from(d[2]);
    let hblank = ((u32::from(d[4] & 0x0f)) << 8) | u32::from(d[3]);
    let vactive = ((u32::from(d[7] >> 4)) << 8) | u32::from(d[5]);
    let vblank = ((u32::from(d[7] & 0x0f)) << 8) | u32::from(d[6]);
    let htot = hactive + hblank;
    let vtot = vactive + vblank;
    if htot == 0 || vtot == 0 {
        return None;
    }
    let clock_khz = (u32::from(d[0]) | (u32::from(d[1]) << 8)) * 10;
    let hz = (clock_khz as f64 * 1000.0 / (htot * vtot) as f64).round() as u32;
    (24..=500).contains(&hz).then_some(hz)
}

pub fn parse_xrandr_hz(text: &str) -> Option<u32> {
    let mut rates = Vec::new();
    for line in text.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            continue;
        }
        for tok in line.split_whitespace() {
            if tok.contains('*') {
                let num = tok.trim_end_matches(['*', '+']);
                if let Ok(v) = num.parse::<f64>() {
                    if v >= 24.0 && v <= 500.0 {
                        rates.push(v.round() as u32);
                    }
                }
            }
        }
    }
    rates.into_iter().max()
}

pub fn short_hw_name(name: &str) -> String {
    let mut n = name
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    if let Some(i) = n.find(" CPU @").or_else(|| n.find(" @ ")) {
        n.truncate(i);
    }
    for prefix in [
        "Intel Core ",
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon ",
        "AMD ",
        "Intel ",
    ] {
        if let Some(rest) = n.trim().strip_prefix(prefix) {
            n = rest.to_string();
            break;
        }
    }
    n.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when the program is a 32-bit build: an ELF with class 1, or a Windows PE whose
/// machine is i386. Anything unreadable counts as 64-bit, the common case.
pub fn exe_is_32bit(path: &Path) -> bool {
    use std::io::{Read, Seek};
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    // Read up to 64 bytes; stubs and tiny ELF headers are shorter than that.
    let mut head = [0u8; 64];
    let mut n = 0;
    while n < 64 {
        match f.read(&mut head[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => break,
        }
    }
    let head = &head[..n];
    if head.starts_with(b"\x7fELF") {
        return head.len() > 4 && head[4] == 1;
    }
    if head.len() < 64 || !head.starts_with(b"MZ") {
        return false;
    }
    let pe = u32::from_le_bytes([head[60], head[61], head[62], head[63]]) as u64;
    let mut sig = [0u8; 6];
    if f.seek(std::io::SeekFrom::Start(pe)).is_err() || f.read_exact(&mut sig).is_err() {
        return false;
    }
    &sig[..4] == b"PE\0\0" && u16::from_le_bytes([sig[4], sig[5]]) == 0x14c
}

/// MangoHud's 32-bit library, which a 32-bit game needs to show the counter or take
/// the frame cap. The `mangohud` script picks it through `$LIB`.
pub fn has_mangohud32() -> bool {
    [
        "/usr/lib/i386-linux-gnu/mangohud/libMangoHud.so",
        "/usr/lib32/mangohud/libMangoHud.so",
        "/usr/lib/mangohud/libMangoHud.so",
        "/usr/lib/mangohud/lib32/libMangoHud.so",
    ]
    .iter()
    .any(|p| exe_is_32bit(Path::new(p)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn detects_32bit_pe_and_elf() {
        let dir = std::env::temp_dir().join(format!("igloo-arch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pe = |machine: u16| {
            let mut b = vec![0u8; 0x90];
            b[0] = b'M';
            b[1] = b'Z';
            b[60] = 0x80;
            b[0x80..0x84].copy_from_slice(b"PE\0\0");
            b[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
            b
        };
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        let cases = [
            ("a32.exe", pe(0x14c), true),
            ("a64.exe", pe(0x8664), false),
            ("e32", { let mut e = elf.clone(); e[4] = 1; e }, true),
            ("e64", { let mut e = elf.clone(); e[4] = 2; e }, false),
            ("sh", b"#!/bin/sh\n".repeat(10), false),
        ];
        for (name, bytes, want) in cases {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(exe_is_32bit(&p), want, "{name}");
        }
        assert!(!exe_is_32bit(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    use super::*;

    #[test]
    fn lspci_lines_give_cards() {
        let text = r#"00:02.0 "VGA compatible controller" "Intel Corporation" "Alder Lake-S GT1 [UHD Graphics 730]" -r0c "Gigabyte" "Device d000"
01:00.0 "VGA compatible controller" "NVIDIA Corporation" "TU116 [GeForce GTX 1660]" -ra1 "Gigabyte" "Device 404c"
03:00.0 "3D controller" "Advanced Micro Devices, Inc. [AMD/ATI]" "Navi 31 [Radeon RX 7900 XTX]" "" ""
00:1f.3 "Audio device" "Intel Corporation" "Device""#;
        let g = parse_lspci(text);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].vendor, "Intel");
        assert_eq!(g[1].name, "NVIDIA GeForce GTX 1660");
        assert_eq!(g[2].vendor, "AMD");
    }

    #[test]
    fn dlss_frame_generation_is_rtx_40_and_newer_only() {
        let nv = |name: &str| SystemInfo {
            gpus: vec![Gpu {
                name: name.into(),
                vendor: "NVIDIA",
                vram_gb: Some(6.0),
            }],
            ..SystemInfo::default()
        };
        assert!(!nv("NVIDIA GeForce GTX 1660").supports_dlss_framegen());
        assert!(nv("NVIDIA GeForce RTX 4070").supports_dlss_framegen());
        assert!(nv("NVIDIA GeForce RTX 5080").supports_dlss_framegen());
    }

    #[test]
    fn xrandr_hz_parses_active_mode() {
        let sample = "Screen 0: minimum 8 x 8, current 1920 x 1080\nDP-1 connected primary 1920x1080+0+0\n   1920x1080    144.00*+  60.00\n";
        assert_eq!(parse_xrandr_hz(sample), Some(144));
    }

    /// An 18-byte detailed timing descriptor for 1920x1080 at `hz` (60 → 148.5
    /// MHz pixel clock, 120 → 297 MHz; both with the 2200x1125 HDMI totals).
    fn dtd_1080p(hz: u32) -> [u8; 18] {
        let clock = match hz {
            60 => 14850u32,
            120 => 29700,
            _ => panic!("test clock missing for {hz}"),
        };
        [
            (clock & 0xff) as u8,
            (clock >> 8) as u8,
            0x80, 0x18, 0x71, // hactive 1920, hblank 280
            0x38, 0x2d, 0x40, // vactive 1080, vblank 45
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]
    }

    #[test]
    fn edid_base_block_preferred_timing() {
        let mut edid = vec![0u8; 128];
        edid[54..72].copy_from_slice(&dtd_1080p(60));
        assert_eq!(parse_edid_hz(&edid), Some(60));
    }

    #[test]
    fn edid_cta_extension_carries_120hz() {
        // Base block with only the 60 Hz preferred timing, then one CTA-861
        // extension whose trailing detailed timings add 75/100/120.
        let mut edid = vec![0u8; 256];
        edid[54..72].copy_from_slice(&dtd_1080p(60));
        edid[126] = 1;
        edid[128] = 0x02; // CTA extension tag
        edid[130] = (128 - 36) as u8; // two 18-byte descriptors at the block end
        edid[128 + 92..128 + 110].copy_from_slice(&dtd_1080p(120));
        edid[128 + 110..128 + 128].copy_from_slice(&dtd_1080p(60));
        assert_eq!(parse_edid_hz(&edid), Some(120));
    }

    #[test]
    fn edid_text_descriptors_are_not_modes() {
        // An all-zero descriptor and a clock-0 name descriptor carry no refresh.
        let mut edid = vec![0u8; 128];
        edid[54..72].copy_from_slice(&[0u8; 18]);
        edid[72..90].copy_from_slice(&[0, 0, 0x41, 0x2f, 0x2f, 0x2f, 0x2f, 0x2f, 0x01, 0x23, 0x0a, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]);
        assert_eq!(parse_edid_hz(&edid), None);
    }
}
