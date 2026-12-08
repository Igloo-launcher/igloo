//! Application state, background hardware/runner discovery, job tracking, and file pickers.

use crate::dialogs::{PickKind, Target};
use crate::jobs::{self, Shared};
use crate::runner::Runner;
use crate::settings::{Game, Library, Settings};
use crate::system::SystemInfo;
use eframe::egui;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// Covers downloading at once. Enough to fill a page quickly without a burst of subprocesses.
const MAX_ART_FETCH: usize = 4;

/// Cover-art loading state for a game, keyed by its library id.
pub enum ArtState {
    Loading,
    Ready(egui::TextureHandle),
    Missing,
}

type ArtMsg = (String, Result<(usize, usize, Vec<u8>), String>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Library,
    BigPicture,
    Epic,
    Downloads,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Tune,
    Launch,
    Log,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Offline,
    /// Per-store filters, matched against `Game::source`.
    Steam,
    Epic,
    Heroic,
    Lutris,
    Faugus,
    Manual,
}

impl Filter {
    /// The label shown on the menu entry and nowhere else.
    pub fn store_label(self) -> Option<&'static str> {
        match self {
            Filter::Steam => Some("Steam"),
            Filter::Epic => Some("Epic"),
            Filter::Heroic => Some("Heroic"),
            Filter::Lutris => Some("Lutris"),
            Filter::Faugus => Some("Faugus"),
            Filter::Manual => Some("Manual"),
            _ => None,
        }
    }
}

/// What the Epic shelf is showing. Everything here comes from data we actually have:
/// `legendary` knows what is installed, and our own library knows what was imported.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EpicKind {
    All,
    /// Only games that are not on disk yet. Installed games need no filter: they are
    /// already in the library sidebar, tracked by `source_key`.
    NotInstalled,
}

/// How the Stores shelf is ordered. Size needs legendary's cached `disk` for each
/// game; titles without a cached size fall to the bottom so they never jump around.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EpicSort {
    NameAsc,
    SizeDesc,
    SizeAsc,
}

/// What a running download should be remembered as once it finishes.
#[derive(Clone, Debug)]
pub struct JobMeta {
    pub title: String,
    pub store: String,
    /// "Install" or "Update".
    pub kind: String,
    pub app_name: String,
}

pub enum Modal {
    AddManual {
        name: String,
        exe: String,
        native: bool,
    },
    Remove(String),
    /// Confirmed uninstall: delete the files and drop the entry.
    Uninstall(String),
    ResetPrefix(String),
    /// Where an Epic download goes and which prefix it will run in.
    EpicInstall {
        app_name: String,
        title: String,
        base: String,
        prefix: String,
        /// "Linux" or "Windows": which build of the game to download.
        platform: String,
    },
    /// Moving an installed Epic game to another drive.
    EpicMove {
        app_name: String,
        title: String,
        base: String,
    },
}

pub struct Discovery {
    pub system: SystemInfo,
    pub runners: Vec<Runner>,
    pub lsfg_present: bool,
    pub lsfg_dll_present: bool,
    pub lsfg32: bool,
    pub imported: Vec<crate::importer::ImportedGame>,
}

pub struct App {
    pub s: Settings,
    pub lib: Library,
    pub page: Page,
    pub tab: Tab,
    pub filter: Filter,
    pub epic_kind: EpicKind,
    pub epic_sort: EpicSort,
    pub search: String,
    pub selected: Option<String>,
    pub bp_focus: usize,
    pub modal: Option<Modal>,
    /// The banner message plus the page it was raised on: it only shows there.
    pub notice: Option<(String, bool, Instant, Page)>,

    pub system: Option<SystemInfo>,
    pub runners: Vec<Runner>,
    pub lsfg_present: bool,
    pub lsfg_dll_present: bool,
    /// Whether the installed lsfg-vk layer can load into a 32-bit game.
    pub lsfg32: bool,
    /// 32-bit check per game exe, read once instead of every frame.
    pub exe32: HashMap<PathBuf, bool>,
    discover_rx: Option<Receiver<Discovery>>,

    pub job: Option<(String, Shared)>,
    pub job_result_rx: Option<Receiver<(String, Result<u64, String>)>>,
    /// Set for downloads that should land in the Downloads history when they finish.
    pub job_meta: Option<JobMeta>,
    /// Newest transfer numbers scraped from legendary's log, if the running job reports any.
    pub progress: Option<crate::epic::Progress>,
    /// Epic game whose page is open on the Epic shelf.
    pub epic_selected: Option<String>,
    /// Prefix chosen in the install dialog, applied when the game joins the library.
    pending_prefix: Option<(String, std::path::PathBuf)>,
    /// Which build the install dialog picked, for the job that is about to start.
    epic_pending_platform: String,
    /// Set after a successful `legendary move`; the library entry is repointed once the
    /// refreshed install list arrives.
    pending_move: Option<String>,
    /// Epic app that just finished installing and still needs to be added to the library.
    pending_add: Option<String>,
    picker: Option<(Target, Receiver<Option<PathBuf>>)>,

    pub proton_source: crate::proton_dl::Source,
    pub proton_releases: Vec<crate::proton_dl::Release>,
    pub proton_fetching: bool,
    pub proton_installing: Option<String>,
    pub proton_error: Option<String>,
    proton_fetch_rx: Option<Receiver<Result<Vec<crate::proton_dl::Release>, String>>>,
    proton_install_rx: Option<Receiver<(String, Result<PathBuf, String>)>>,

    pub art: HashMap<String, ArtState>,
    /// The Igloo mark, rasterised once and reused so the 24 px bar mark stays clean.
    logo_tex: Option<egui::TextureHandle>,
    /// The Windows 11 mark, decoded from the embedded PNG once and uploaded as a texture.
    pub win_tex: Option<egui::TextureHandle>,
    /// Real store marks (Steam/Epic/Heroic/Faugus), cached per store name.
    pub brand_tex: std::collections::HashMap<String, egui::TextureHandle>,
    /// Wide banner art for the selected game's page, so it looks like a store page.
    pub hero: HashMap<String, ArtState>,
    /// Memoised "does this install ship Steamworks?" answers, keyed by game id.
    pub steamworks: HashMap<String, bool>,
    /// Small square icons for the library rows (opt-in).
    pub icons: HashMap<String, ArtState>,
    /// Steam's transparent title logos, drawn over the hero banner so the page
    /// looks like a store page (the game's own wordmark, not our text).
    pub logos: HashMap<String, ArtState>,
    /// The small penguin mark for Linux builds, uploaded once and drawn as an image.
    art_tx: Sender<ArtMsg>,
    art_rx: Receiver<ArtMsg>,
    /// Covers downloading right now, so a long grid cannot spawn dozens at once.
    art_inflight: usize,
    /// Covers waiting for a free slot. Kept short: only what is on screen matters.
    art_queue: VecDeque<(String, String, Option<u64>, String)>,
    hero_tx: Sender<ArtMsg>,
    hero_rx: Receiver<ArtMsg>,
    icon_tx: Sender<ArtMsg>,
    icon_rx: Receiver<ArtMsg>,
    logo_tx: Sender<ArtMsg>,
    logo_rx: Receiver<ArtMsg>,

    pub epic_games: Vec<crate::epic::EpicGame>,
    /// What `legendary` reports as installed on this disk (size, version, exe).
    pub epic_installed: Vec<crate::epic::InstalledGame>,
    pub epic_account: Option<String>,
    pub epic_bin: Option<PathBuf>,
    pub epic_error: Option<String>,
    pub epic_fetching: bool,
    pub epic_filter: String,
    epic_rx: Option<
        Receiver<(
            Result<(Vec<crate::epic::EpicGame>, Vec<crate::epic::InstalledGame>), String>,
            Option<String>,
        )>,
    >,
    /// Which app a fast "check for updates" is running for, so its button can show progress.
    pub epic_checking: Option<String>,
    /// app_name → latest version, for games a check found an update for. Drives the Update button.
    pub epic_update_avail: std::collections::HashMap<String, String>,
    epic_check_rx: Option<Receiver<(String, Result<Option<String>, String>)>>,
    /// Sizes Epic reports for a game, so the detail page can show what it will cost to install.
    pub epic_info: std::collections::HashMap<String, crate::epic::GameInfo>,
    /// Store description per Epic app name, when the catalog actually has prose for it.
    pub epic_desc: std::collections::HashMap<String, String>,
    /// Which app the size lookup is running for.
    pub epic_info_loading: Option<String>,
    epic_info_rx: Option<
        Receiver<(String, Result<crate::epic::GameInfo, String>, Option<String>)>,
    >,
    /// The sign-in viewport (a real separate OS window), centered over the main one.
    pub signin_open: bool,
    pub signin_paste: String,
    pub signin_pos: Option<egui::Pos2>,
    /// Frames since the sign-in viewport opened; the one-time size command fires on
    /// frame 2, once the window exists, so dragging is never fought afterwards.
    pub signin_frames: u32,
    /// The Epic account id when the sign-in dialog opened; if it changes while the
    /// dialog is open (browser flow, legendary CLI), the login is adopted and the
    /// dialog closes by itself.
    signin_baseline: Option<String>,
    signin_next_check: f64,
    /// The automatic `legendary auth` webview process, when one is running.
    pub epic_auth_rx: Option<Receiver<Result<(), String>>>,
    /// The login that was active before the automatic sign-in started; restored
    /// if the flow fails so no account is ever lost.
    epic_auth_backup: Option<String>,
    /// ProtonDB ratings for Steam games, keyed by Steam app id.
    pub protondb: HashMap<u64, crate::protondb::Summary>,
    pub protondb_pending: std::collections::HashSet<u64>,
    /// App ids ProtonDB had no answer for, so the UI can stop spinning and say so.
    pub protondb_missing: std::collections::HashSet<u64>,
    protondb_rx: Option<Receiver<(u64, Result<crate::protondb::Summary, String>)>>,
    /// A running tool install (pkexec + the host package manager), one at a time.
    pub dep_install: Option<(crate::deps::Dep, Receiver<Result<(), String>>)>,
    /// A running OptiScaler release download; answers with the release tag.
    pub opti_dl: Option<Receiver<Result<String, String>>>,
    /// Steam app ids resolved by title for games the library has no id for (an
    /// Epic title that was never imported from Steam). `None` means "asked and
    /// there is no Steam twin", so the page does not ask again.
    pub appid_cache: HashMap<String, Option<u64>>,
    pub appid_pending: std::collections::HashSet<String>,
    appid_rx: Option<Receiver<(String, Option<u64>)>>,
    /// The AreWeAntiCheatYet database, fetched once in the background and cached
    /// on disk for a week.
    pub anticheat: Option<crate::anticheat::Db>,
    anticheat_rx: Option<Receiver<Result<crate::anticheat::Db, String>>>,

    pub shot: Option<ShotState>,
    /// Set once the window has been moved to the middle of the monitor.
    pub centered: bool,
    /// Where the last centring request asked the window to go, so the next frame can
    /// measure how far the window manager actually put it and cancel that offset.
    pub center_request: Option<egui::Pos2>,
    /// Frames still to wait before measuring the result of the last request (the window
    /// manager decorates and moves asynchronously, so an early read is a lie).
    pub center_wait: u8,
    /// Last outer size seen, and how many frames it has stayed the same. Centring waits
    /// until the decoration has stopped changing the frame, or the target moves under us.
    pub center_size: Option<egui::Vec2>,
    pub center_stable: u8,
    pub center_tries: u8,
}

pub struct ShotState {
    pub dir: PathBuf,
    pub step: u32,
    pub wait: u32,
    pub sent: bool,
    pub done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::apply(&cc.egui_ctx);
        let (s, settings_problem) = Settings::load_checked();
        let (lib, library_problem) = Library::load_checked();
        let selected = s
            .selected_game
            .clone()
            .filter(|id| lib.get(id).is_some())
            .or_else(|| lib.games.first().map(|g| g.id.clone()));

        let (art_tx, art_rx) = mpsc::channel();
        let (hero_tx, hero_rx) = mpsc::channel();
        let (icon_tx, icon_rx) = mpsc::channel();
        let (logo_tx, logo_rx) = mpsc::channel();
        let epic_path = s.epic_path.clone();
        let mut app = Self {
            s,
            lib,
            page: Page::Library,
            tab: Tab::Overview,
            filter: Filter::All,
            epic_kind: EpicKind::All,
            epic_sort: EpicSort::NameAsc,
            search: String::new(),
            selected,
            bp_focus: 0,
            modal: None,
            notice: None,
            system: None,
            runners: Vec::new(),
            lsfg_present: false,
            lsfg_dll_present: false,
            lsfg32: false,
            exe32: HashMap::new(),
            discover_rx: None,
            job: None,
            job_result_rx: None,
            job_meta: None,
            progress: None,
            epic_selected: None,
            pending_prefix: None,
            epic_pending_platform: "Windows".into(),
            pending_add: None,
            pending_move: None,
            picker: None,
            proton_source: crate::proton_dl::Source::ProtonCachyOS,
            proton_releases: Vec::new(),
            proton_fetching: false,
            proton_installing: None,
            proton_error: None,
            proton_fetch_rx: None,
            proton_install_rx: None,
            art: HashMap::new(),
            logo_tex: None,
            win_tex: None,
            brand_tex: std::collections::HashMap::new(),
            hero: HashMap::new(),
            steamworks: HashMap::new(),
            icons: HashMap::new(),
            logos: HashMap::new(),
            art_tx,
            art_rx,
            art_inflight: 0,
            art_queue: VecDeque::new(),
            hero_tx,
            hero_rx,
            icon_tx,
            icon_rx,
            logo_tx,
            logo_rx,
            epic_games: Vec::new(),
            epic_account: crate::epic::account(),
            epic_bin: crate::epic::find(&epic_path),
            epic_error: None,
            epic_fetching: false,
            epic_filter: String::new(),
            epic_rx: None,
            epic_checking: None,
            epic_update_avail: std::collections::HashMap::new(),
            epic_check_rx: None,
            epic_info: std::collections::HashMap::new(),
            epic_desc: std::collections::HashMap::new(),
            epic_info_loading: None,
            epic_info_rx: None,
            signin_open: false,
            signin_paste: String::new(),
            signin_pos: None,
            signin_frames: 0,
            signin_baseline: None,
            signin_next_check: 0.0,
            epic_auth_rx: None,
            epic_auth_backup: None,
            protondb: HashMap::new(),
            protondb_pending: std::collections::HashSet::new(),
            protondb_missing: std::collections::HashSet::new(),
            protondb_rx: None,
            dep_install: None,
            opti_dl: None,
            appid_cache: HashMap::new(),
            appid_pending: std::collections::HashSet::new(),
            appid_rx: None,
            anticheat: None,
            anticheat_rx: None,
            epic_installed: Vec::new(),
            centered: false,
            center_request: None,
            center_wait: 0,
            center_size: None,
            center_stable: 0,
            center_tries: 0,
            shot: std::env::var_os("LAUNCHER_SELF_SHOT").map(|d| ShotState {
                dir: PathBuf::from(d),
                step: 0,
                wait: 300,
                sent: false,
                done: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            }),
        };
        if let Some(msg) = library_problem.or(settings_problem) {
            app.notify(msg, true);
        }
        app.refresh_discovery(&cc.egui_ctx);
        app
    }

    pub fn refresh_discovery(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let d = Discovery {
                system: SystemInfo::detect(),
                runners: crate::runner::discover(),
                lsfg_present: crate::lsfg::find().is_some(),
                lsfg_dll_present: crate::lsfg::find_dll().is_some(),
                lsfg32: crate::lsfg::find().is_some_and(|s| crate::lsfg::runs_in_32bit(&s)),
                imported: crate::importer::discover_all(),
            };
            let _ = tx.send(d);
            repaint.request_repaint();
        });
        self.discover_rx = Some(rx);
    }

    /// Lazily loads a game's cover art (cache first, then the store's own CDN, no key needed).
    /// Idempotent: does nothing if art is off, already loaded, or already in flight.
    pub fn ensure_art(&mut self, id: &str, ctx: &egui::Context) {
        if !self.s.fetch_art || self.art.contains_key(id) {
            return;
        }
        let Some(game) = self.lib.get(id) else {
            return;
        };
        let name = game.name.clone();
        let steam_appid = game.steam_appid;
        let source_key = game.source_key.clone();
        self.ensure_cover(id, &name, steam_appid, &source_key, ctx);
    }

    /// The same cover lookup for a game that is not in the library yet (the Epic page lists
    /// titles you have not added).
    pub fn ensure_cover(
        &mut self,
        id: &str,
        name: &str,
        steam_appid: Option<u64>,
        source_key: &str,
        ctx: &egui::Context,
    ) {
        if !self.s.fetch_art || self.art.contains_key(id) {
            return;
        }
        let name = name.to_string();
        let source_key = source_key.to_string();
        let key = id.to_string();
        let api_key = self.s.steamgriddb_key.clone();
        self.art.insert(key.clone(), ArtState::Loading);
        // A scrolling list asks for every row it draws. Four at a time keeps the machine quiet
        // and still fills the page top-down; the rest wait their turn in poll().
        if self.art_inflight >= MAX_ART_FETCH {
            if self.art_queue.len() < 200 {
                self.art_queue.push_back((key, name, steam_appid, source_key));
            }
            return;
        }
        self.start_cover(key, name, steam_appid, source_key, &api_key, ctx);
    }

    /// Spawns one cover download. The caller has already reserved `ArtState::Loading`.
    fn start_cover(
        &mut self,
        key: String,
        name: String,
        steam_appid: Option<u64>,
        source_key: String,
        api_key: &str,
        ctx: &egui::Context,
    ) {
        let api_key = api_key.to_string();
        self.art_inflight += 1;
        let tx = self.art_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let path = match crate::art::cached(&key) {
                    Some(p) => p,
                    None => crate::art::fetch_cover(
                        &name,
                        steam_appid,
                        &source_key,
                        &api_key,
                        &key,
                    )?,
                };
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let img = crate::png::decode(&bytes)?;
                Ok::<(usize, usize, Vec<u8>), String>((img.width as usize, img.height as usize, img.rgba))
            })();
            let _ = tx.send((key, result));
            repaint.request_repaint();
        });
    }

    /// Lazily loads the wide banner shown across the top of a game's page. Same keyless sources
    /// as the cover; a missing banner just leaves the page with its compact header.
    pub fn ensure_hero(&mut self, id: &str, ctx: &egui::Context) {
        if !self.s.fetch_art || self.hero.contains_key(id) {
            return;
        }
        let Some(game) = self.lib.get(id) else {
            return;
        };
        let name = game.name.clone();
        let steam_appid = game.steam_appid;
        let source_key = game.source_key.clone();
        let key = id.to_string();
        self.hero.insert(key.clone(), ArtState::Loading);
        let tx = self.hero_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let path = match crate::art::cached_hero(&key) {
                    Some(p) => p,
                    None => crate::art::fetch_hero(&name, steam_appid, &source_key, &key)?,
                };
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let img = crate::png::decode(&bytes)?;
                Ok::<(usize, usize, Vec<u8>), String>((img.width as usize, img.height as usize, img.rgba))
            })();
            let _ = tx.send((key, result));
            repaint.request_repaint();
        });
    }

    /// Forgets all loaded/failed art so it is re-evaluated (used when art settings change).
    /// Whether this game's install ships Steamworks. Cached: it walks the game directory.
    pub fn uses_steamworks(&mut self, g: &crate::settings::Game) -> bool {
        if let Some(v) = self.steamworks.get(&g.id) {
            return *v;
        }
        let v = crate::ops::ships_steamworks(&g.exe);
        self.steamworks.insert(g.id.clone(), v);
        v
    }
    pub fn ensure_icon(&mut self, id: &str, ctx: &egui::Context) {
        if !self.s.fetch_icons || self.icons.contains_key(id) {
            return;
        }
        let Some(game) = self.lib.get(id) else {
            return;
        };
        let name = game.name.clone();
        let steam_appid = game.steam_appid;
        let source_key = game.source_key.clone();
        let key = id.to_string();
        self.icons.insert(key.clone(), ArtState::Loading);
        let tx = self.icon_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let path = match crate::art::cached_icon(&key) {
                    Some(p) => p,
                    None => crate::art::fetch_icon(&name, steam_appid, &source_key, &key)?,
                };
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let img = crate::png::decode(&bytes)?;
                Ok::<(usize, usize, Vec<u8>), String>((img.width as usize, img.height as usize, img.rgba))
            })();
            let _ = tx.send((key, result));
            repaint.request_repaint();
        });
    }

    /// Lazily loads Steam's transparent title-logo PNG for a game so the banner can
    /// draw the wordmark at bottom-left instead of painting our own centered text on
    /// top of the art. Reuses the same keyless appid chain as `ensure_hero`; a miss
    /// leaves the game to fall back to the compact text overlay.
    pub fn ensure_logo(&mut self, id: &str, ctx: &egui::Context) {
        if !self.s.fetch_art || self.logos.contains_key(id) {
            return;
        }
        let Some(game) = self.lib.get(id) else {
            return;
        };
        let name = game.name.clone();
        let steam_appid = game.steam_appid;
        let source_key = game.source_key.clone();
        let key = id.to_string();
        self.logos.insert(key.clone(), ArtState::Loading);
        let tx = self.logo_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let path = match crate::art::cached_logo(&key) {
                    Some(p) => p,
                    None => crate::art::fetch_logo(&name, steam_appid, &source_key, &key)?,
                };
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let img = crate::png::decode(&bytes)?;
                Ok::<(usize, usize, Vec<u8>), String>((img.width as usize, img.height as usize, img.rgba))
            })();
            let _ = tx.send((key, result));
            repaint.request_repaint();
        });
    }

    pub fn clear_art(&mut self) {
        self.art.clear();
        self.hero.clear();
        self.icons.clear();
        self.logos.clear();
        self.art_queue.clear();
    }

    /// The Igloo mark as a texture, rasterised once at 96 px and scaled down.
    ///
    /// The bar draws the rounded tile icon (the same one the dock and the menu use),
    /// resampled from the 512 px master, so it stays crisp instead of being scaled up
    /// from a smaller bitmap.
    pub fn logo_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        if let Some(tex) = &self.logo_tex {
            return tex.clone();
        }
        let size = 96u32;
        let px = crate::logo::icon_rgba(size);
        let image = egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &px);
        let tex = ctx.load_texture("igloo-icon", image, egui::TextureOptions::LINEAR);
        self.logo_tex = Some(tex.clone());
        tex
    }

    /// The Windows 11 mark as a cached texture, decoded from the embedded PNG once.
    /// Rows draw it tinted, so the real panes keep their exact proportions at any size.
    pub fn win_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        if let Some(tex) = &self.win_tex {
            return tex.clone();
        }
        let img = crate::icons::win_decoded_96().expect("the embedded Windows PNG must decode");
        let (w, h) = (img.width as usize, img.height as usize);
        let image =
            egui::ColorImage::from_rgba_unmultiplied([w, h], &img.rgba);
        let tex = ctx.load_texture("windows-mark", image, egui::TextureOptions::LINEAR);
        self.win_tex = Some(tex.clone());
        tex
    }

    /// A store's real mark as a cached tinted texture, decoded from the embedded PNGs
    /// once. Returns `None` for stores without an embedded mark (Manual and anything
    /// unknown keep their glyph instead).
    pub fn brand_texture(&mut self, ctx: &egui::Context, store: &str) -> Option<egui::TextureHandle> {
        let id = format!("brand-{store}");
        if let Some(tex) = self.brand_tex.get(store) {
            return Some(tex.clone());
        }
        let img = match crate::icons::brand_decoded(store, true) {
            Ok(img) => img,
            Err(_) => return None,
        };
        let (w, h) = (img.width as usize, img.height as usize);
        let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &img.rgba);
        let tex = ctx.load_texture(id, image, egui::TextureOptions::LINEAR);
        self.brand_tex.insert(store.to_string(), tex.clone());
        Some(tex)
    }

    /// Opens the sign-in dialog as a real separate OS window, centered over the
    /// main window.
    pub fn epic_open_signin(&mut self, ctx: &egui::Context) {
        let main = ctx.input(|i| i.viewport().outer_rect).unwrap_or(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1392.0, 888.0)));
        let (w, h) = (540.0, 350.0);
        let x = (main.left() + main.right() - w) / 2.0;
        let y = (main.top() + main.bottom() - h) / 2.0;
        self.signin_pos = Some(egui::pos2(x.max(0.0), y.max(0.0)));
        self.signin_open = true;
        self.signin_frames = 0;
        self.signin_baseline = crate::epic::current_account_id();
        self.signin_next_check = 0.0;
        self.epic_start_auto_signin(ctx);
    }

    /// Starts legendary's automatic webview login in the background: it opens its
    /// own login window, intercepts the exchange code itself and exits when done.
    /// The paste field in the dialog stays as the fallback for setups where the
    /// webview cannot run. The previous login is backed up and restored on failure.
    pub fn epic_start_auto_signin(&mut self, ctx: &egui::Context) {
        if self.epic_auth_rx.is_some() {
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            return;
        };
        self.epic_auth_backup = crate::epic::current_user_json();
        if let Err(e) = crate::epic::auth_delete(&bin) {
            self.notify(format!("Could not clear the current login first: {e}"), true);
            self.epic_auth_backup = None;
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.epic_auth_rx = Some(rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let mut cmd = crate::epic::auth_webview_cmd(&bin);
            let out = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output();
            let res = match out {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => {
                    let text = format!(
                        "{}{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    Err(text
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("legendary auth failed")
                        .trim()
                        .to_string())
                }
                Err(e) => Err(format!("Could not run legendary auth: {e}")),
            };
            let _ = tx.send(res);
            repaint.request_repaint();
        });
    }

    /// Exchanges the pasted web code for a legendary login, saves it as a named
    /// account and re-reads the library. The previous login is backed up and put
    /// back if the exchange fails.
    pub fn epic_finish_signin(&mut self, paste: String, ctx: &egui::Context) {
        let code = match crate::epic::extract_code(&paste) {
            Ok(c) => c,
            Err(e) => {
                self.notify(e, true);
                return;
            }
        };
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("No legendary found; install it first.", true);
            return;
        };
        let backup = crate::epic::current_user_json();
        if backup.is_some() {
            if let Err(e) = crate::epic::auth_delete(&bin) {
                self.notify(format!("Could not clear the current login first: {e}"), true);
                return;
            }
        }
        if let Err(e) = crate::epic::auth_with_code(&bin, &code) {
            if let Some(text) = backup {
                crate::epic::restore_user_json(&text);
            }
            self.notify(format!("Sign-in failed: {e}"), true);
            return;
        }
        match crate::epic::save_current_account() {
            Ok(name) => {
                self.epic_account = Some(name.clone());
                // The shelf must not show the previous account's games while the
                // new one is being read.
                self.epic_games.clear();
                self.epic_info.clear();
                self.notify(format!("Signed in as {name}. Reading the library…"), false);
                self.signin_open = false;
                self.epic_refresh(ctx);
            }
            Err(e) => self.notify(e, true),
        }
    }

    /// Makes a saved login the active one and re-reads the library.
    pub fn epic_switch_account(&mut self, slug: &str, ctx: &egui::Context) {
        if let Err(e) = crate::epic::switch_account(slug) {
            self.notify(e, true);
            return;
        }
        let shown = crate::epic::account().unwrap_or_else(|| slug.to_string());
        self.epic_account = Some(shown.clone());
        self.epic_games.clear();
        self.epic_info.clear();
        self.notify(format!("Switched to {shown}. Reading the library…"), false);
        self.epic_refresh(ctx);
    }

    /// Removes the current login (a saved account file keeps it restorable).
    pub fn epic_sign_out(&mut self, ctx: &egui::Context) {
        let bin = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path));
        if let Some(bin) = bin {
            if let Err(e) = crate::epic::auth_delete(&bin) {
                self.notify(format!("Could not sign out: {e}"), true);
                return;
            }
        }
        self.epic_account = None;
        self.epic_games.clear();
        self.epic_info.clear();
        self.notify("Signed out of Epic. Saved accounts stay in the account menu.", false);
        self.epic_refresh(ctx);
    }

    /// Installs a missing tool through the host package manager in the background,
    /// then re-checks PATH so the feature that needs it unlocks without a restart.
    pub fn install_dep(&mut self, dep: crate::deps::Dep) {
        if self.dep_install.is_some() {
            return;
        }
        let Some(cmd) = dep.install_cmd(|c| crate::runner::which(c).is_some()) else {
            self.notify(
                format!("Igloo cannot install {} on this system. Get it from {}", dep.label(), dep.homepage()),
                true,
            );
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let res = match std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(std::process::Stdio::null())
                .output()
            {
                Ok(o) if o.status.success() => Ok(()),
                // pkexec exits 126 when the password prompt is dismissed.
                Ok(o) if matches!(o.status.code(), Some(126 | 127)) => {
                    Err("the password prompt was cancelled.".to_string())
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr);
                    let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                    Err(if line.is_empty() {
                        format!("{} exited with {}", cmd[1], o.status)
                    } else {
                        line.to_string()
                    })
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(res);
        });
        self.dep_install = Some((dep, rx));
    }

    /// Downloads the newest OptiScaler release into `data_root/optiscaler`, where
    /// `optiscaler::find_source` already looks, in the background.
    pub fn download_optiscaler(&mut self) {
        if self.opti_dl.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let dest = crate::paths::data_root().join("optiscaler");
            let _ = tx.send(crate::optiscaler::download_latest(&dest));
        });
        self.opti_dl = Some(rx);
    }

    /// Re-reads which tools are in PATH, after an install.
    fn refresh_tools(&mut self) {
        if let Some(sys) = self.system.as_mut() {
            sys.has_gamemode = crate::runner::which("gamemoderun").is_some();
            sys.has_mangohud = crate::runner::which("mangohud").is_some();
            sys.has_umu = crate::runner::umu_run().is_some();
            sys.net_backend = crate::net::detect_backend();
        }
    }

    /// The game's options as the launch will really apply them: a 32-bit game drops
    /// what cannot load into it (see `tune::adapt_32bit`). Returns the notes too.
    pub fn launch_view(&mut self, g: &Game) -> (Game, SystemInfo, Vec<String>) {
        let mut game = g.clone();
        let mut sys = self.system.clone().unwrap_or_default();
        let is32 = *self
            .exe32
            .entry(g.exe.clone())
            .or_insert_with(|| crate::system::exe_is_32bit(&g.exe));
        let mut notes = if is32 {
            crate::tune::adapt_32bit(&mut game, &mut sys, self.lsfg32)
        } else {
            Vec::new()
        };
        // lsfg-vk only hooks the Windows presentation path; native games cannot use it.
        if game.native && game.perf.lsfg.on {
            game.perf.lsfg.on = false;
            notes.push(
                "Native game: lsfg-vk frame generation is off (it hooks the Windows presentation path)."
                    .to_string(),
            );
        }
        (game, sys, notes)
    }

    pub fn notify(&mut self, msg: impl Into<String>, error: bool) {
        let text = msg.into();
        // A notice can quote a path ("Could not create /home/you/...") or a folder name,
        // so streamer mode scrubs it here as well as in the views.
        let text = if self.s.streamer_mode {
            crate::paths::scrub(&text)
        } else {
            text
        };
        self.notice = Some((text, error, Instant::now(), self.page));
    }

    pub fn selected_game(&self) -> Option<&Game> {
        self.selected.as_deref().and_then(|id| self.lib.get(id))
    }

    pub fn select(&mut self, id: String) {
        self.selected = Some(id.clone());
        self.s.selected_game = Some(id);
        self.s.save();
    }

    /// Adds a manual game, or selects the existing one when the same program is
    /// already in the library (the + .exe button can be pressed twice). Returns the
    /// id of the entry that ended up selected.
    pub fn add_game(&mut self, name: String, exe: PathBuf, native: bool) -> String {
        if let Some(g) = self
            .lib
            .games
            .iter()
            .find(|g| g.exe.as_os_str() == exe.as_os_str())
        {
            let id = g.id.clone();
            self.select(id.clone());
            self.page = Page::Library;
            self.tab = Tab::Overview;
            return id;
        }
        let id = self.lib.unique_id(&name);
        let mut game = Game {
            id: id.clone(),
            name,
            exe,
            native,
            ..Game::default()
        };
        if self.s.auto_tune_on_add {
            if let Some(sys) = &self.system {
                crate::tune::apply_recommended(&mut game, sys, &self.s);
            }
        }
        self.lib.games.push(game);
        self.lib.save();
        self.select(id.clone());
        self.page = Page::Library;
        self.tab = Tab::Overview;
        id
    }

    pub fn apply_recommended_to(&mut self, id: &str) {
        let Some(sys) = self.system.clone() else {
            self.notify("Still detecting hardware…", true);
            return;
        };
        if let Some(g) = self.lib.get_mut(id) {
            crate::tune::apply_recommended(g, &sys, &self.s);
            let name = g.name.clone();
            self.lib.save();
            self.notify(format!("Applied hardware-recommended settings to {name}."), false);
        }
    }

    pub fn apply_recommended_all(&mut self) {
        let Some(sys) = self.system.clone() else {
            self.notify("Still detecting hardware…", true);
            return;
        };
        let count = self.lib.games.len();
        for g in &mut self.lib.games {
            crate::tune::apply_recommended(g, &sys, &self.s);
        }
        self.lib.save();
        self.notify(
            format!("Applied hardware-recommended settings to {count} game(s)."),
            false,
        );
    }

    pub fn merge_imported(&mut self, items: Vec<crate::importer::ImportedGame>, include_ignored: bool) -> usize {
        if include_ignored {
            self.lib.ignored_sources.clear();
        }
        let sys = self.system.clone();
        let mut added = 0;
        for item in items {
            if !include_ignored && self.lib.ignored_sources.contains(&item.source_key) {
                continue;
            }
            let exists = self.lib.games.iter().any(|g| {
                (!g.source_key.is_empty() && g.source_key == item.source_key)
                    || (!item.exe.as_os_str().is_empty() && g.exe == item.exe)
            });
            if exists {
                continue;
            }
            let id = self.lib.unique_id(&item.name);
            let mut game = Game {
                id,
                name: item.name,
                exe: item.exe,
                native: item.native,
                prefix: item.prefix,
                args: item.args,
                source: item.source,
                source_key: item.source_key,
                steam_appid: item.steam_appid,
                ..Game::default()
            };
            if self.s.auto_tune_on_add {
                if let Some(sys) = &sys {
                    crate::tune::apply_recommended(&mut game, sys, &self.s);
                }
            }
            self.lib.games.push(game);
            added += 1;
        }
        if added > 0 {
            if self.selected.is_none() {
                self.selected = self.lib.games.first().map(|g| g.id.clone());
            }
            self.lib.save();
        }
        added
    }

    pub fn import_stores_now(&mut self) {
        let items = crate::importer::discover_all();
        let added = self.merge_imported(items, true);
        if added > 0 {
            self.notify(format!("Imported {added} game(s) from your launchers."), false);
        } else {
            self.notify("Scan complete. No new games found.", false);
        }
    }

    /// Import from a single launcher chosen in the import menu.
    pub fn import_from(&mut self, source: crate::importer::Source) {
        let items = source.discover();
        let name = source.label();
        let added = self.merge_imported(items, true);
        if added > 0 {
            self.notify(format!("Imported {added} game(s) from {name}."), false);
        } else {
            self.notify(format!("{name} scan complete. No new games found."), false);
        }
    }

    pub fn toggle_offline(&mut self, id: &str) {
        if let Some(g) = self.lib.get_mut(id) {
            g.offline = !g.offline;
            let state = if g.offline { "blocked" } else { "allowed" };
            let name = g.name.clone();
            self.lib.save();
            self.notify(format!("Internet {state} for {name}."), false);
        }
    }

    pub fn play(&mut self, id: &str, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(|(_, j)| j.lock().unwrap().running) {
            self.notify("A game is already running. Stop it first.", true);
            return;
        }
        let Some(game) = self.lib.get(id).cloned() else {
            return;
        };
        let sys = self.system.clone().unwrap_or_default();
        let settings = self.s.clone();
        let runners = self.runners.clone();
        let job = jobs::Job::new(Some(ctx.clone()));
        let job_bg = job.clone();
        let game_id = game.id.clone();
        let log_path = crate::paths::logs_dir().join(format!("{}.log", game.id));
        let (tx, rx) = mpsc::channel();
        self.job = Some((game_id.clone(), job));
        self.job_result_rx = Some(rx);

        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::ops::launch_game(job_bg.clone(), game, settings, sys, runners);
            jobs::finish(
                &job_bg,
                res.as_ref().map(|_| ()).map_err(Clone::clone),
                Some(log_path),
            );
            let _ = tx.send((game_id, res));
            repaint.request_repaint();
        });
    }


/// CLI entry for per-game start-menu shortcuts: `igloo --launch <game-id>`.
/// Loads the library and settings from disk, runs the game through the normal
/// pipeline (tuning, isolation, runners) and waits for it to finish.
pub fn launch_by_id(id: &str) -> Result<(), String> {
    let settings = crate::settings::Settings::load();
    let lib = crate::settings::Library::load();
    let Some(game) = lib.get(id).cloned() else {
        return Err(format!("No game with id {id} in the library."));
    };
    let sys = crate::system::SystemInfo::detect();
    let runners = crate::runner::discover();
    let job = jobs::Job::new(None);
    let log_path = crate::paths::logs_dir().join(format!("{}.log", game.id));
    let res = crate::ops::launch_game(job.clone(), game, settings, sys, runners);
    let res = res.map(|_| ()).map_err(|e| e);
    jobs::finish(
        &job,
        res.clone(),
        Some(log_path),
    );
    res
}

    pub fn stop_running(&self) {
        if let Some((_, j)) = &self.job {
            jobs::stop(j);
        }
    }

    // ---------- Epic Games (legendary) ----------

    /// Re-reads the Epic library through `legendary` on a worker thread. Cheap
    /// enough to call on page entry: it uses legendary's cached manifests.
    pub fn epic_refresh(&mut self, ctx: &egui::Context) {
        self.epic_bin = crate::epic::find(&self.s.epic_path);
        self.epic_account = crate::epic::account();
        let Some(bin) = self.epic_bin.clone() else {
            self.epic_games.clear();
            self.epic_error = None;
            return;
        };
        if self.epic_fetching {
            return;
        }
        self.epic_fetching = true;
        self.epic_error = None;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            // Epic's launcher API has outage days (HTTP 500), which takes legendary's
            // whole list down. Heroic keeps a cached copy of the same library, so a
            // failed live read falls back to that instead of an empty shelf.
            let mut notice: Option<String> = None;
            let games = match crate::epic::owned_games(&bin) {
                Ok(games) => Ok(games),
                Err(e) => {
                    let msg = if e.contains("500") {
                        notice = Some(
                            "Epic's servers are erroring right now, so this shelf is the last \
                             library Heroic saved. Games may be missing until Epic recovers."
                                .to_string(),
                        );
                        "Epic outage".to_string()
                    } else {
                        e
                    };
                    match crate::epic::heroic_library_cache() {
                        Ok(cached) if !cached.is_empty() => Ok(cached),
                        _ => Err(msg),
                    }
                }
            };
            let installed = crate::epic::installed_info(&bin);
            let _ = tx.send((games.map(|g| (g, installed)), notice.clone()));
            repaint.request_repaint();
        });
        self.epic_rx = Some(rx);
    }

    /// Asks where an Epic download should go before starting it, the way a store does.
    pub fn epic_ask_install(&mut self, app_name: &str) {
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        let base = crate::epic::install_dir(&self.s.epic_install_dir)
            .display()
            .to_string();
        let prefix = self
            .s
            .prefixes_root()
            .join(crate::paths::slug(&title))
            .display()
            .to_string();
        let linux = self
            .epic_games
            .iter()
            .find(|g| g.app_name == app_name)
            .is_some_and(|g| g.linux);
        self.modal = Some(Modal::EpicInstall {
            app_name: app_name.to_string(),
            title,
            base,
            prefix,
            platform: if linux { "Linux".into() } else { "Windows".into() },
        });
    }

    /// Starts the download with the folder and prefix the install dialog collected.
    pub fn epic_install_with(
        &mut self,
        app_name: &str,
        base: &str,
        prefix: &str,
        platform: &str,
        ctx: &egui::Context,
    ) {
        let base = base.trim();
        if !base.is_empty() {
            self.s.epic_install_dir = base.to_string();
            self.s.save();
        }
        let prefix = prefix.trim();
        self.pending_prefix = if prefix.is_empty() {
            None
        } else {
            Some((app_name.to_string(), std::path::PathBuf::from(prefix)))
        };
        self.epic_pending_platform = platform.to_string();
        self.epic_download(app_name, ctx);
    }

    /// Asks where an installed Epic game should live. Defaults to the folder next to its
    /// current install so "move" never surprises anyone with a random drive.
    pub fn epic_ask_move(&mut self, app_name: &str) {
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        let current = self
            .epic_installed
            .iter()
            .find(|i| i.app_name == app_name)
            .map(|i| i.path.clone());
        let base = current
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| crate::epic::install_dir(&self.s.epic_install_dir))
            .display()
            .to_string();
        self.modal = Some(Modal::EpicMove {
            app_name: app_name.to_string(),
            title,
            base,
        });
    }

    /// Moves an installed game to the folder picked in the dialog. `legendary` relocates the
    /// files and its own records; the library entry follows once the install list refreshes.
    pub fn epic_move_with(&mut self, app_name: &str, base: &str, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(|(_, j)| j.lock().unwrap().running) {
            self.notify("Something is already running. Stop it first.", true);
            return;
        }
        let base = base.trim();
        if base.is_empty() {
            self.notify("Pick a folder to move the game to.", true);
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("legendary is not installed yet.", true);
            return;
        };
        let Some(src) = self
            .epic_installed
            .iter()
            .find(|i| i.app_name == app_name)
            .map(|i| i.path.clone())
        else {
            self.notify("That game is not installed, so there is nothing to move.", true);
            return;
        };
        let dir = std::path::PathBuf::from(base);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.notify(format!("Could not create {}: {e}", dir.display()), true);
            return;
        }
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        self.pending_move = Some(app_name.to_string());
        let id = format!("epic:{app_name}");
        let cmd = crate::epic::move_cmd(&bin, app_name, &src, &dir);
        self.job_meta = Some(JobMeta {
            title: title.clone(),
            store: "Epic Games".into(),
            kind: "Move".into(),
            app_name: app_name.to_string(),
        });
        self.start_job(id, format!("Moving {title}"), cmd, ctx);
    }

    /// Downloads one owned Epic game into the chosen folder, streaming
    /// `legendary`'s progress into the shared job log.
    pub fn epic_download(&mut self, app_name: &str, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(|(_, j)| j.lock().unwrap().running) {
            self.notify("Something is already running. Stop it first.", true);
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("legendary is not installed yet.", true);
            return;
        };
        let base = crate::epic::install_dir(&self.s.epic_install_dir);
        if let Err(e) = std::fs::create_dir_all(&base) {
            self.notify(format!("Could not create {}: {e}", base.display()), true);
            return;
        }
        let title = self
            .epic_games
            .iter()
            .find(|g| g.app_name == app_name)
            .map(|g| g.title.clone())
            .unwrap_or_else(|| app_name.to_string());
        let id = format!("epic:{app_name}");
        let cmd = crate::epic::install_cmd(&bin, app_name, &base, &self.epic_pending_platform);
        self.job_meta = Some(JobMeta {
            title: title.clone(),
            store: "Epic Games".into(),
            kind: "Install".into(),
            app_name: app_name.to_string(),
        });
        self.start_job(id, format!("Downloading {title}"), cmd, ctx);
    }

    /// Fast check for whether an installed Epic game has a newer build, on a worker thread.
    /// This only compares version strings with Epic (it never reads the game's files), so it
    /// returns in seconds even for a 40 GB game. The real download stays behind `epic_update`.
    pub fn epic_check_updates(&mut self, app_name: &str, ctx: &egui::Context) {
        if self.epic_checking.is_some() {
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("legendary is not installed yet.", true);
            return;
        };
        self.epic_checking = Some(app_name.to_string());
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let app = app_name.to_string();
        std::thread::spawn(move || {
            let res = crate::epic::check_update(&bin, &app);
            let _ = tx.send((app, res));
            repaint.request_repaint();
        });
        self.epic_check_rx = Some(rx);
    }

    /// Opens a game's own page: selects it and starts the (one-off, cached) size lookup.
    /// Ask ProtonDB how a Steam game rates under Proton. Cached for a week on disk, so this
    /// normally answers without touching the network.
    /// Fetches the AreWeAntiCheatYet database once (cached on disk for a week)
    /// so compatibility answers are instant everywhere.
    pub fn ensure_anticheat(&mut self, ctx: &egui::Context) {
        if self.anticheat.is_some() || self.anticheat_rx.is_some() {
            return;
        }
        if let Some(db) = crate::anticheat::cached() {
            self.anticheat = Some(db);
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.anticheat_rx = Some(rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::anticheat::fetch_and_cache();
            let _ = tx.send(res);
            repaint.request_repaint();
        });
    }

    pub fn ensure_protondb(&mut self, appid: u64, ctx: &egui::Context) {
        if self.protondb.contains_key(&appid) || !self.protondb_pending.insert(appid) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.protondb_rx = Some(rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::protondb::summary(appid);
            let _ = tx.send((appid, res));
            repaint.request_repaint();
        });
    }

    /// ProtonDB for a game whose Steam id is not known locally: Steam's own
    /// keyless search resolves the app id by title (once, cached), then the
    /// usual summary fetch. Epic titles the library never imported from Steam
    /// reach ProtonDB this way instead of leaving the row spinning forever.
    pub fn ensure_protondb_for_title(&mut self, key: &str, title: &str, ctx: &egui::Context) {
        if let Some(id) = self.appid_cache.get(key) {
            if let Some(id) = id {
                self.ensure_protondb(*id, ctx);
            }
            return;
        }
        if !self.appid_pending.insert(key.to_string()) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.appid_rx = Some(rx);
        let repaint = ctx.clone();
        let title = title.to_string();
        let key = key.to_string();
        std::thread::spawn(move || {
            let id = crate::art::steam_search_appid(&title);
            let _ = tx.send((key, id));
            repaint.request_repaint();
        });
    }

    pub fn epic_open(&mut self, app_name: &str, ctx: &egui::Context) {
        self.epic_selected = Some(app_name.to_string());
        self.epic_load_info(app_name, ctx);
    }

    /// Asks legendary how big the download and the installed game are. It is a metadata call,
    /// so no game bytes are fetched and it is safe to run whenever a game's page is opened.
    pub fn epic_load_info(&mut self, app_name: &str, ctx: &egui::Context) {
        if self.epic_info.contains_key(app_name) || self.epic_info_loading.is_some() {
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            return;
        };
        let catalog = self
            .epic_games
            .iter()
            .find(|g| g.app_name == app_name)
            .map(|g| {
                (
                    g.namespace.clone(),
                    g.catalog_id.clone(),
                    g.title.clone(),
                    g.folder.clone(),
                )
            });
        self.epic_info_loading = Some(app_name.to_string());
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let app = app_name.to_string();
        std::thread::spawn(move || {
            let res = crate::epic::game_info(&bin, &app);
            // The store description lives in Epic's catalog, a second round trip.
            let desc = catalog.and_then(|(ns, id, title, folder)| {
                crate::epic::description(&ns, &id, &title, &folder).ok()
            });
            let _ = tx.send((app, res, desc));
            repaint.request_repaint();
        });
        self.epic_info_rx = Some(rx);
    }

    /// Brings an installed Epic game up to date. `legendary` only fetches changed chunks,
    /// and exits quickly when the game is already current.
    pub fn epic_update(&mut self, app_name: &str, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(|(_, j)| j.lock().unwrap().running) {
            self.notify("Something is already running. Stop it first.", true);
            return;
        }
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("legendary is not installed yet.", true);
            return;
        };
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        // legendary patches whatever folder it recorded. If that folder moved or was made by
        // Heroic, adopt the real one instead of refusing to update.
        if self.epic_installed.iter().any(|g| g.app_name == app_name) {
            match crate::epic::adopt_install(app_name) {
                Ok(dir) => {
                    let moved = self
                        .epic_installed
                        .iter()
                        .find(|g| g.app_name == app_name)
                        .is_some_and(|g| g.path != dir);
                    if moved {
                        self.notify(
                            format!("Found {title} at {}. Updating it there.", dir.display()),
                            false,
                        );
                    }
                }
                Err(e) => {
                    self.notify(
                        format!("Cannot update {title}: {e}. Press Download to install it again."),
                        true,
                    );
                    return;
                }
            }
        }
        // Say up front when Epic's tool must read the whole install before it can patch it.
        // Otherwise a 40 GB hash pass looks like a hung download.
        if crate::epic::needs_verification(app_name) {
            let size = self
                .epic_installed
                .iter()
                .find(|g| g.app_name == app_name)
                .map(|g| crate::paths::human_bytes(g.size))
                .unwrap_or_else(|| "the installed files".to_string());
            self.notify(
                format!(
                    "{title} was installed by another launcher, so its {size} of files are read once before patching. That pass shows no percentage; the download after it is quick."
                ),
                false,
            );
        }
        let id = format!("epic:{app_name}");
        let cmd = crate::epic::update_cmd(&bin, app_name);
        self.job_meta = Some(JobMeta {
            title: title.clone(),
            store: "Epic Games".into(),
            kind: "Update".into(),
            app_name: app_name.to_string(),
        });
        self.start_job(id, format!("Updating {title}"), cmd, ctx);
    }

    /// Opens a title Epic delegates to another launcher in that launcher.
    ///
    /// The download happens there (The EA App, Ubisoft Connect), not here: legendary
    /// refuses those games. Returns the launcher name so the caller can keep its copy
    /// in step with what actually happened.
    pub fn epic_open_in_launcher(&mut self, app_name: &str, launcher: &str) {
        let Some(bin) = self
            .epic_bin
            .clone()
            .or_else(|| crate::epic::find(&self.s.epic_path))
        else {
            self.notify("legendary is not installed yet.", true);
            return;
        };
        let mut cmd = crate::epic::activate_cmd(&bin, app_name, launcher);
        match cmd.spawn() {
            Ok(_) => self.notify(
                format!(
                    "Opening {launcher}. Install and run the game there, then add its .exe here with + .exe."
                ),
                false,
            ),
            Err(e) => self.notify(format!("Could not start {launcher}: {e}"), true),
        }
    }

    /// Puts an install in the download queue without starting it, so several games can be
    /// lined up and the Downloads page decides when each one runs.
    pub fn queue_install(&mut self, app_name: &str, platform: &str) {
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        if self
            .lib
            .queue
            .iter()
            .any(|q| q.store == "Epic Games" && q.app_name == app_name)
        {
            self.notify(format!("{title} is already in the download queue."), false);
            return;
        }
        self.lib.queue.push(crate::settings::Download {
            title: title.clone(),
            store: "Epic Games".into(),
            kind: "Install".into(),
            added: crate::paths::now_secs(),
            app_name: app_name.to_string(),
            platform: platform.to_string(),
            ..Default::default()
        });
        self.lib.save();
        self.notify(
            format!("{title} was added to the download queue."),
            false,
        );
    }

    /// Puts an available update in the download queue. It stays there until the user presses
    /// Start on the Downloads page, or it begins immediately when `auto_start_downloads` is on.
    pub fn enqueue_update(&mut self, app_name: &str, ctx: &egui::Context) {
        let title = self
            .epic_title(app_name)
            .unwrap_or_else(|| app_name.to_string());
        if self
            .lib
            .queue
            .iter()
            .any(|q| q.store == "Epic Games" && q.app_name == app_name)
        {
            self.notify(format!("{title} is already in the download queue."), false);
            return;
        }
        let latest = self.epic_update_avail.get(app_name).cloned().unwrap_or_default();
        self.lib.queue.push(crate::settings::Download {
            title: title.clone(),
            store: "Epic Games".into(),
            kind: "Update".into(),
            added: crate::paths::now_secs(),
            app_name: app_name.to_string(),
            version: latest,
            platform: "Windows".into(),
            ..Default::default()
        });
        self.lib.save();
        self.notify(
            format!("{title} was added to the download queue."),
            false,
        );
        if self.s.auto_start_downloads && !self.is_running(None) {
            self.start_queued(app_name, ctx);
        }
    }

    /// Starts the queue entry for `app_name` and takes it out of the queue.
    pub fn start_queued(&mut self, app_name: &str, ctx: &egui::Context) {
        if self.is_running(None) {
            self.notify("Something is already running. Stop it first.", true);
            return;
        }
        let Some(pos) = self.lib.queue.iter().position(|q| q.app_name == app_name) else {
            return;
        };
        let entry = self.lib.queue.remove(pos);
        self.lib.save();
        if entry.store != "Epic Games" {
            self.notify(
                format!("{} cannot be downloaded by this launcher yet.", entry.store),
                true,
            );
            return;
        }
        if entry.kind == "Install" {
            // The queue remembers which build was picked when it was added.
            if !entry.platform.is_empty() {
                self.epic_pending_platform = entry.platform.clone();
            }
            self.epic_download(app_name, ctx);
        } else {
            self.epic_update(app_name, ctx);
        }
    }

    /// Drops one entry from the queue without downloading it.
    pub fn remove_queued(&mut self, app_name: &str) {
        let before = self.lib.queue.len();
        self.lib.queue.retain(|q| q.app_name != app_name);
        if self.lib.queue.len() != before {
            self.lib.save();
        }
    }

    /// Puts a download that failed back where it came from, so nothing is silently lost.
    fn requeue(&mut self, meta: JobMeta) {
        if self
            .lib
            .queue
            .iter()
            .any(|q| q.store == meta.store && q.app_name == meta.app_name)
        {
            return;
        }
        self.lib.queue.push(crate::settings::Download {
            title: meta.title,
            store: meta.store,
            kind: meta.kind,
            added: crate::paths::now_secs(),
            app_name: meta.app_name,
            platform: "Windows".into(),
            ..Default::default()
        });
        self.lib.save();
    }

    /// Display name for an Epic app, from the store list or what is installed.
    fn epic_title(&self, app_name: &str) -> Option<String> {
        self.epic_games
            .iter()
            .find(|g| g.app_name == app_name)
            .map(|g| g.title.clone())
            .or_else(|| {
                self.epic_installed
                    .iter()
                    .find(|i| i.app_name == app_name)
                    .map(|i| i.title.clone())
            })
    }

    /// Adds a finished download to the history, replacing an older entry for the same game.
    fn record_download(&mut self, meta: JobMeta) {
        let inst = self
            .epic_installed
            .iter()
            .find(|i| i.app_name == meta.app_name)
            .cloned();
        let entry = crate::settings::Download {
            title: meta.title,
            store: meta.store,
            kind: meta.kind,
            size: inst.as_ref().map(|i| i.size).unwrap_or(0),
            finished: crate::paths::now_secs(),
            added: 0,
            app_name: meta.app_name,
            version: inst.as_ref().map(|i| i.version.clone()).unwrap_or_default(),
            platform: inst
                .as_ref()
                .map(|i| i.platform.clone())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "Windows".into()),
            exe: inst.and_then(|i| i.exe),
        };
        self.lib
            .downloads
            .retain(|d| !(d.store == entry.store && d.app_name == entry.app_name));
        self.lib.downloads.insert(0, entry);
        self.lib.downloads.truncate(50);
        self.lib.save();
    }

    pub fn clear_downloads(&mut self) {
        if self.lib.downloads.is_empty() {
            return;
        }
        self.lib.downloads.clear();
        self.lib.save();
    }

    /// Turns an Epic install into a library game so it can be played and tuned like any other.
    /// `navigate` moves to the library and selects it; auto-import after a download leaves the
    /// user where they are.
    pub fn add_epic_game(&mut self, app_name: &str, navigate: bool) -> Option<String> {
        let inst = self
            .epic_installed
            .iter()
            .find(|i| i.app_name == app_name)
            .cloned()?;
        if let Some(g) = self
            .lib
            .games
            .iter()
            .find(|g| g.source_key == format!("epic:{app_name}"))
        {
            let id = g.id.clone();
            if navigate {
                self.selected = Some(id.clone());
                self.page = Page::Library;
            }
            return Some(id);
        }
        let exe = inst.exe.clone().unwrap_or_else(|| inst.path.clone());
        // The same install may already be in the library under another store's key
        // (a Heroic or Faugus import). Adopt that entry instead of adding a twin.
        let twin = self
            .lib
            .games
            .iter()
            .position(|g| g.exe.as_os_str() == exe.as_os_str());
        if let Some(i) = twin {
            let id = self.lib.games[i].id.clone();
            self.lib.games[i].source = "Epic".into();
            self.lib.games[i].source_key = format!("epic:{app_name}");
            self.lib.save();
            if navigate {
                self.selected = Some(id.clone());
                self.page = Page::Library;
            }
            return Some(id);
        }
        if !exe.is_file() {
            if navigate {
                self.notify(
                    format!(
                        "Could not find the game's program in {}.",
                        inst.path.display()
                    ),
                    true,
                );
            }
            return None;
        }
        let id = self.lib.unique_id(&inst.title);
        let mut g = crate::settings::Game {
            id: id.clone(),
            name: inst.title.clone(),
            exe: exe.clone(),
            working_dir: Some(inst.path.clone()),
            native: inst.platform.eq_ignore_ascii_case("linux"),
            source: "Epic".into(),
            source_key: format!("epic:{app_name}"),
            ..Default::default()
        };
        // The prefix picked in the install dialog wins; otherwise the game gets the usual one.
        if let Some((name, dir)) = self.pending_prefix.take() {
            if name == app_name {
                g.prefix = Some(dir);
            }
        }
        if let Some(sys) = &self.system {
            crate::tune::apply_recommended(&mut g, sys, &self.s);
        }
        self.lib.games.push(g);
        self.lib.save();
        self.epic_selected = Some(app_name.to_string());
        if navigate {
            self.selected = Some(id.clone());
            self.page = Page::Library;
        }
        Some(id)
    }

    /// Installs the `legendary` CLI itself (pipx first, then pip --user).
    pub fn epic_install_tool(&mut self, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(|(_, j)| j.lock().unwrap().running) {
            self.notify("Something is already running. Stop it first.", true);
            return;
        }
        let cmd = if crate::runner::which("pipx").is_some() {
            let mut c = std::process::Command::new("pipx");
            c.args(["install", "legendary-gl"]);
            c
        } else {
            let mut c = std::process::Command::new("pip3");
            c.args(["install", "--user", "legendary-gl"]);
            c
        };
        self.job_meta = None;
        self.start_job("epic:install-tool".into(), "Installing legendary".into(), cmd, ctx);
    }

    /// Runs a prepared command in the shared job slot, with its output in the log.
    fn start_job(
        &mut self,
        id: String,
        stage: String,
        mut cmd: std::process::Command,
        ctx: &egui::Context,
    ) {
        let job = jobs::Job::new(Some(ctx.clone()));
        jobs::stage(&job, stage);
        self.progress = None;
        let job_bg = job.clone();
        let (tx, rx) = mpsc::channel();
        self.job = Some((id.clone(), job));
        self.job_result_rx = Some(rx);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = jobs::run(&job_bg, &mut cmd).map(|d| d.as_secs());
            jobs::finish(&job_bg, res.as_ref().map(|_| ()).map_err(Clone::clone), None);
            let _ = tx.send((id, res));
            repaint.request_repaint();
        });
    }

    pub fn is_running(&self, id: Option<&str>) -> bool {
        let Some((jid, j)) = &self.job else {
            return false;
        };
        if !j.lock().unwrap().running {
            return false;
        }
        match id {
            Some(target) => jid == target,
            None => true,
        }
    }

    pub fn pick(&mut self, target: Target, kind: PickKind, title: &str, filter: Option<(&str, &[&str])>, start: Option<String>, ctx: &egui::Context) {
        if self.picker.is_some() {
            return;
        }
        if !crate::dialogs::available() {
            match target {
                Target::AddExe => {
                    self.modal = Some(Modal::AddManual {
                        name: String::new(),
                        exe: String::new(),
                        native: false,
                    });
                }
                Target::AddNative => {
                    self.modal = Some(Modal::AddManual {
                        name: String::new(),
                        exe: String::new(),
                        native: true,
                    });
                }
                _ => self.notify("No file picker found. Type the path, or install Zenity from Settings.", true),
            }
            return;
        }
        let title = title.to_string();
        let filter_owned = filter.map(|(n, exts)| {
            (
                n.to_string(),
                exts.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            )
        });
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let picked = match &filter_owned {
                Some((n, exts)) => {
                    let refs: Vec<&str> = exts.iter().map(String::as_str).collect();
                    crate::dialogs::pick(kind, &title, Some((n.as_str(), &refs)), start.as_deref())
                }
                None => crate::dialogs::pick(kind, &title, None, start.as_deref()),
            };
            let _ = tx.send(picked);
            repaint.request_repaint();
        });
        self.picker = Some((target, rx));
    }

    pub fn open_path(&mut self, path: &std::path::Path) {
        if let Err(e) = crate::dialogs::open(&path.display().to_string()) {
            self.notify(e, true);
        }
    }

    /// Hands a Steam game off to the Steam client's own downloader through a `steam://`
    /// deep link: install/resume, verify or uninstall. No credentials and no touching
    /// Steam's library bookkeeping ourselves; Steam does the work and shows its own prompts.
    pub fn steam_action(&mut self, verb: &str, appid: u64, note: &str) {
        match crate::dialogs::open(&format!("steam://{verb}/{appid}")) {
            Ok(()) => self.notify(note.to_string(), false),
            Err(e) => self.notify(e, true),
        }
    }

    /// Uninstalls a game: deletes the files through whichever store owns them, then drops
    /// the library entry.
    ///
    /// Each store keeps its own bookkeeping, so there is no single delete that works for
    /// all of them: Epic has to go through legendary (it owns the records as well as the
    /// files), Steam uninstalls through its own dialog, and anything we added ourselves has
    /// its install folder deleted directly. Being wrong here deletes user data, so every
    /// path is deliberate.
    pub fn uninstall_game(&mut self, id: &str, ctx: &egui::Context) {
        let Some(g) = self.lib.get(id).cloned() else {
            return;
        };
        crate::desktop::remove_game_shortcut(id).ok();

        // Epic: legendary removes the files and rewrites its records in one pass.
        if let Some(app_name) = g.source_key.strip_prefix("epic:") {
            match crate::epic::find(&self.s.epic_path) {
                Some(bin) => {
                    let cmd = crate::epic::uninstall_cmd(&bin, app_name);
                    self.start_job(
                        format!("epic:{app_name}"),
                        format!("Uninstalling {}", g.name),
                        cmd,
                        ctx,
                    );
                }
                None => {
                    self.notify(
                        "legendary was not found, so Epic could not uninstall this game.".to_string(),
                        true,
                    );
                    return;
                }
            }
            self.note_kept_prefix(&g);
            self.forget_game(id);
            return;
        }

        // Steam owns its files; its own uninstall dialog does the deleting.
        if let Some(appid) = g.steam_appid {
            self.steam_action(
                "uninstall",
                appid,
                &format!("Opening Steam to uninstall {}…", g.name),
            );
            self.note_kept_prefix(&g);
            self.forget_game(id);
            return;
        }

        // Everything else: the install folder is ours to delete.
        let dir = install_root(&g);
        if !safe_to_delete(&dir) {
            self.notify(
                format!(
                    "{} is outside the places Igloo deletes, so nothing was removed. Open its folder and delete it by hand.",
                    g.name
                ),
                true,
            );
            return;
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {
                self.notify(format!("Uninstalled {}.", g.name), false);
                self.note_kept_prefix(&g);
                self.forget_game(id);
            }
            Err(e) => self.notify(
                format!("Could not delete {}: {e}", crate::paths::scrub(&dir.display().to_string())),
                true,
            ),
        }
    }

    /// Tells the user where the game's Wine prefix was left when an uninstall keeps it.
    ///
    /// A prefix holds the Windows half of a game, and that includes save files
    /// (`AppData/Roaming/<game>`), so deleting it on uninstall could erase progress. It
    /// stays, and the notice says where it is so it can be removed on purpose.
    fn note_kept_prefix(&mut self, g: &crate::settings::Game) {
        let pfx = g.effective_prefix(&self.s);
        if pfx.starts_with(crate::paths::data_root().join("prefixes")) && pfx.is_dir() {
            self.notify(
                format!(
                    "Its Wine prefix was kept at {} because it can hold save files.",
                    crate::paths::scrub(&pfx.display().to_string())
                ),
                false,
            );
        }
    }

    /// Drops a game from the library after its files are gone.
    fn forget_game(&mut self, id: &str) {
        self.lib.games.retain(|g| g.id != id);
        self.lib.save();
        if self.selected.as_deref() == Some(id) {
            self.selected = self.lib.games.first().map(|g| g.id.clone());
        }
        self.art.remove(id);
        self.hero.remove(id);
        self.icons.remove(id);
        self.logos.remove(id);
    }

    pub fn fetch_proton_releases(&mut self, ctx: &egui::Context) {
        if self.proton_fetching {
            return;
        }
        self.proton_fetching = true;
        self.proton_error = None;
        let source = self.proton_source;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::proton_dl::fetch_releases(source);
            let _ = tx.send(res);
            repaint.request_repaint();
        });
        self.proton_fetch_rx = Some(rx);
    }

    pub fn install_proton_release(&mut self, rel: crate::proton_dl::Release, ctx: &egui::Context) {
        if self.proton_installing.is_some() {
            self.notify("Another Proton download is already in progress.", true);
            return;
        }
        self.proton_installing = Some(rel.tag.clone());
        self.proton_error = None;
        let dest = crate::proton_dl::install_dir();
        let tag = rel.tag.clone();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let res = crate::proton_dl::install_release(&rel, &dest);
            let _ = tx.send((tag, res));
            repaint.request_repaint();
        });
        self.proton_install_rx = Some(rx);
    }

    pub fn remove_proton_release(&mut self, rel: &crate::proton_dl::Release, ctx: &egui::Context) {
        let dest = crate::proton_dl::install_dir();
        match crate::proton_dl::remove_installed(rel, &dest) {
            Ok(()) => {
                self.notify(format!("Removed {}.", rel.tag), false);
                self.refresh_discovery(ctx);
            }
            Err(e) => self.notify(e, true),
        }
    }

    /// legendary logs its download numbers once a second; keep the newest reading so the
    /// Downloads page can show a real percentage and speed instead of a spinner.
    fn sync_progress(&mut self) {
        let tail: Vec<String> = match &self.job {
            Some((_, j)) => {
                let j = j.lock().unwrap();
                if j.running {
                    j.log.iter().rev().take(12).cloned().collect()
                } else {
                    return;
                }
            }
            None => return,
        };
        let mut p = self.progress.unwrap_or_default();
        let mut got = false;
        for line in tail.iter().rev() {
            got |= p.feed(line);
        }
        if got {
            self.progress = Some(p);
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.sync_progress();
        if let Some(rx) = &self.discover_rx {
            if let Ok(d) = rx.try_recv() {
                self.system = Some(d.system.clone());
                self.runners = d.runners;
                self.lsfg_present = d.lsfg_present;
                self.lsfg_dll_present = d.lsfg_dll_present;
                self.lsfg32 = d.lsfg32;
                self.discover_rx = None;
                if self.s.auto_import_stores {
                    let added = self.merge_imported(d.imported, false);
                    if added > 0 && self.shot.is_none() {
                        self.notify(
                            format!("Auto-imported {added} game(s) from Steam & Heroic."),
                            false,
                        );
                    }
                }
                // Auto-tune any newly imported/untuned games if auto_tune_on_add is enabled.
                if self.s.auto_tune_on_add {
                    let mut changed = false;
                    for g in &mut self.lib.games {
                        if !g.perf.hardware_tuned {
                            crate::tune::apply_recommended(g, &d.system, &self.s);
                            changed = true;
                        }
                    }
                    if changed {
                        self.lib.save();
                    }
                }
            }
        }

        if let Some(rx) = &self.job_result_rx {
            if let Ok((id, res)) = rx.try_recv() {
                self.job_result_rx = None;
                // An exit code of 0 is not proof that legendary did the job: for a title it
                // refuses (one that has to go through another launcher) it prints
                // `[cli] ERROR: ...` and still exits cleanly. Trust its own error line.
                let printed_error = if res.is_ok() {
                    self.job
                        .as_ref()
                        .filter(|(jid, _)| jid == &id)
                        .and_then(|(_, j)| {
                            legend_printed_error(id.starts_with("epic:"), &j.lock().unwrap().log)
                        })
                } else {
                    None
                };
                let succeeded = res.is_ok() && printed_error.is_none();
                if let Some(err) = &printed_error {
                    let stopped = self
                        .job
                        .as_ref()
                        .is_some_and(|(_, j)| j.lock().unwrap().stopped);
                    if !stopped {
                        self.notify(err.clone(), true);
                    }
                }
                match res {
                    Ok(secs) => {
                        if let Some(g) = self.lib.get_mut(&id) {
                            g.last_played = Some(crate::paths::now_secs());
                            g.total_secs += secs;
                            self.lib.save();
                        }
                    }
                    Err(e) => {
                        let stopped = self
                            .job
                            .as_ref()
                            .is_some_and(|(_, j)| j.lock().unwrap().stopped);
                        if !stopped {
                            // Tools like legendary explain themselves on stderr; show that
                            // sentence instead of a bare exit status.
                            let detail = self
                                .job
                                .as_ref()
                                .filter(|(jid, _)| jid == &id)
                                .and_then(|(_, j)| last_error_line(&j.lock().unwrap().log));
                            self.notify(detail.unwrap_or(e), true);
                        }
                    }
                }
                // A finished Epic job changes what is installed (or adds the tool).
                if id.starts_with("epic:") {
                    // legendary reports a no-op update in its own words ("Download size is 0,
                    // the game is either already up to date or has not changed"). Repeat that
                    // instead of leaving a row that only says how long the command ran.
                    let up_to_date = succeeded
                        && self
                            .job
                            .as_ref()
                            .filter(|(jid, _)| jid == &id)
                            .is_some_and(|(_, j)| log_says_up_to_date(&j.lock().unwrap().log));
                    self.epic_refresh(ctx);
                    if let Some(meta) = self.job_meta.take() {
                        if succeeded {
                            if meta.kind == "Update" && up_to_date {
                                self.notify(
                                    format!("{} is already up to date.", meta.title),
                                    false,
                                );
                            } else {
                                // A finished install belongs in the library. The refresh above
                                // reloads `list-installed`; the new game is added once it lands.
                                if meta.kind == "Install" {
                                    self.pending_add = Some(meta.app_name.clone());
                                }
                                // A move is not a download: it gets no Completed row, only a
                                // repointed library entry once the install list refreshes.
                                if meta.kind != "Move" {
                                    self.record_download(meta);
                                } else {
                                    self.notify(format!("Moved {}.", meta.title), false);
                                }
                            }
                        } else {
                            // A failed move must not repoint anything later.
                            self.pending_move = None;
                            // A download that failed goes back in the queue so it is not lost.
                            // The notification above already says why it failed.
                            if meta.kind != "Move" {
                                self.requeue(meta);
                            }
                        }
                    }
                    // With auto-start on, the next waiting item begins as soon as this one ends.
                    if succeeded && self.s.auto_start_downloads {
                        if let Some(next) = self.lib.queue.first().map(|q| q.app_name.clone()) {
                            self.start_queued(&next, ctx);
                        }
                    }
                }
                self.progress = None;
            }
        }

        if let Some(rx) = &self.epic_rx {
            match rx.try_recv() {
                Ok((res, notice)) => {
                self.epic_fetching = false;
                self.epic_rx = None;
                match res {
                    Ok((games, installed)) => {
                        self.epic_games = games;
                        // An installed Linux build is native even if Heroic's cache disagrees.
                        let linux: std::collections::HashSet<String> = installed
                            .iter()
                            .filter(|i| i.platform.eq_ignore_ascii_case("linux"))
                            .map(|i| i.app_name.clone())
                            .collect();
                        for g in &mut self.epic_games {
                            g.native |= linux.contains(&g.app_name);
                        }
                        self.epic_installed = installed.clone();
                        self.epic_error = None;
                        // The install that just finished is on disk now, so it can join the
                        // library without the user pressing anything.
                        // A moved game keeps its library entry but now runs from the new
                        // folder, so point the launcher at the refreshed path.
                        if let Some(name) = self.pending_move.clone() {
                            if let Some(inst) = installed.iter().find(|i| i.app_name == name).cloned() {
                                let key = format!("epic:{name}");
                                if let Some(g) = self
                                    .lib
                                    .games
                                    .iter_mut()
                                    .find(|g| g.source_key == key)
                                {
                                    g.working_dir = Some(inst.path.clone());
                                    if let Some(exe) = inst.exe.clone() {
                                        g.exe = exe;
                                    }
                                    self.lib.save();
                                }
                                self.pending_move = None;
                            }
                        }
                        if let Some(name) = self.pending_add.clone() {
                            if self.add_epic_game(&name, false).is_some() {
                                self.pending_add = None;
                            }
                        }
                        // Epic being down while Heroic's cache saved the shelf must not
                        // look like a fully normal refresh.
                        if let Some(note) = notice {
                            self.notify(note, false);
                        }
                    }
                    Err(e) => {
                        self.epic_error = Some(e);
                    }
                }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // A worker that died must never wedge the Stores page forever.
                    self.epic_fetching = false;
                    self.epic_rx = None;
                    self.epic_error =
                        Some("The Epic library read stopped unexpectedly. Try again.".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // While the sign-in dialog is open with no auth process running, watch for
        // the login changing outside the app (browser flow, legendary CLI): adopt
        // it and close the dialog automatically.
        if self.signin_open && self.epic_auth_rx.is_none() {
            let now = ctx.input(|i| i.time);
            if now >= self.signin_next_check {
                self.signin_next_check = now + 1.0;
                if let Some(id) = crate::epic::current_account_id() {
                    if self.signin_baseline.as_deref() != Some(id.as_str()) {
                        self.signin_baseline = Some(id.clone());
                        match crate::epic::save_current_account() {
                            Ok(name) => {
                                self.epic_account = Some(name.clone());
                                self.epic_games.clear();
                                self.epic_info.clear();
                                self.notify(
                                    format!("Signed in as {name}. Reading the library…"),
                                    false,
                                );
                                self.signin_open = false;
                                self.epic_refresh(ctx);
                            }
                            Err(e) => self.notify(e, true),
                        }
                    }
                }
            }
        }

        // The automatic legendary webview login finished: adopt the new account.
        if let Some(rx) = &self.epic_auth_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.epic_auth_rx = None;
                    match res {
                        Ok(()) => {
                            if crate::epic::current_user_json().is_none() {
                                // The login window was closed without signing in:
                                // not an error, just put the old login back.
                                if let Some(text) = self.epic_auth_backup.take() {
                                    crate::epic::restore_user_json(&text);
                                }
                                self.notify(
                                    "Sign-in cancelled. Your previous login is untouched.",
                                    false,
                                );
                            } else {
                                match crate::epic::save_current_account() {
                                    Ok(name) => {
                                        self.epic_account = Some(name.clone());
                                        self.epic_games.clear();
                                        self.epic_info.clear();
                                        self.epic_auth_backup = None;
                                        self.notify(
                                            format!("Signed in as {name}. Reading the library…"),
                                            false,
                                        );
                                        self.signin_open = false;
                                        self.epic_refresh(ctx);
                                    }
                                    Err(e) => self.notify(e, true),
                                }
                            }
                        }
                        Err(e) => {
                            // Restore the login that was active before the flow so
                            // a failed sign-in never costs an account.
                            if let Some(text) = self.epic_auth_backup.take() {
                                crate::epic::restore_user_json(&text);
                            }
                            self.notify(format!("Automatic sign-in failed: {e}"), true);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.epic_auth_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.epic_check_rx {
            match rx.try_recv() {
                Ok((app, res)) => {
                self.epic_check_rx = None;
                self.epic_checking = None;
                let title = self.epic_title(&app).unwrap_or_else(|| app.clone());
                match res {
                    Ok(Some(latest)) => {
                        self.epic_update_avail.insert(app.clone(), latest.clone());
                        // Finding an update queues it. Starting is the user's call unless they
                        // turned auto-start on in Settings.
                        self.enqueue_update(&app, ctx);
                    }
                    Ok(None) => {
                        self.epic_update_avail.remove(&app);
                        // Nothing newer: drop any stale queue entry for the same app.
                        self.remove_queued(&app);
                        self.notify(format!("{title} is up to date."), false);
                    }
                    Err(e) => self.notify(e, true),
                }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.epic_check_rx = None;
                    self.epic_checking = None;
                    self.notify("The update check stopped unexpectedly. Try again.", true);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // The AreWeAntiCheatYet database arrived (or the fetch failed; the banner
        // simply stays without an anticheat line).
        if let Some(rx) = &self.anticheat_rx {
            if let Ok(res) = rx.try_recv() {
                self.anticheat = res.ok();
                self.anticheat_rx = None;
            }
        }

        if let Some(rx) = &self.opti_dl {
            let res = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("the download stopped unexpectedly.".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(res) = res {
                self.opti_dl = None;
                match res {
                    Ok(tag) => self.notify(format!("OptiScaler {tag} downloaded."), false),
                    Err(e) => self.notify(format!("Could not download OptiScaler: {e}"), true),
                }
            }
        }

        if let Some((dep, rx)) = &self.dep_install {
            let dep = *dep;
            let res = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("the install stopped unexpectedly.".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(res) = res {
                self.dep_install = None;
                self.refresh_tools();
                let name = dep.label();
                match res {
                    Ok(()) if dep.present() => self.notify(format!("{name} installed."), false),
                    Ok(()) => self.notify(
                        format!("The package installed, but {} is still not in PATH.", dep.bin()),
                        true,
                    ),
                    Err(e) => self.notify(format!("Could not install {name}: {e}"), true),
                }
            }
        }

        if let Some(rx) = &self.protondb_rx {
            match rx.try_recv() {
                Ok((appid, res)) => {
                    self.protondb_rx = None;
                    self.protondb_pending.remove(&appid);
                    match res {
                        Ok(summary) => {
                            self.protondb_missing.remove(&appid);
                            self.protondb.insert(appid, summary);
                        }
                        // No rating, or the fetch failed: record it so the page
                        // says so instead of spinning forever.
                        Err(_) => {
                            self.protondb_missing.insert(appid);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.protondb_rx = None;
                    for appid in self.protondb_pending.drain() {
                        self.protondb_missing.insert(appid);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.appid_rx {
            match rx.try_recv() {
                Ok((key, id)) => {
                    self.appid_rx = None;
                    self.appid_pending.remove(&key);
                    if let Some(id) = id {
                        self.ensure_protondb(id, ctx);
                    }
                    self.appid_cache.insert(key, id);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.appid_rx = None;
                    self.appid_pending.clear();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.epic_info_rx {
            match rx.try_recv() {
                Ok((app, res, desc)) => {
                    self.epic_info_rx = None;
                    self.epic_info_loading = None;
                    if let Ok(info) = res {
                        self.epic_info.insert(app.clone(), info);
                    }
                    if let Some(text) = desc {
                        self.epic_desc.insert(app, text);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // The worker died mid-read; a wedged spinner is worse than
                    // a missing size line.
                    self.epic_info_rx = None;
                    self.epic_info_loading = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some((target, rx)) = &self.picker {
            if let Ok(picked) = rx.try_recv() {
                let target = target.clone();
                self.picker = None;
                if let Some(path) = picked {
                    self.handle_picked(ctx, target, path);
                }
            }
        }

        if let Some(rx) = &self.proton_fetch_rx {
            if let Ok(res) = rx.try_recv() {
                self.proton_fetching = false;
                self.proton_fetch_rx = None;
                match res {
                    Ok(rels) => {
                        self.proton_releases = rels;
                        if self.proton_releases.is_empty() {
                            self.proton_error = Some("No compatible Linux archives found in recent releases.".into());
                        }
                    }
                    Err(e) => {
                        self.proton_error = Some(e);
                    }
                }
            }
        }

        if let Some(rx) = &self.proton_install_rx {
            if let Ok((tag, res)) = rx.try_recv() {
                self.proton_installing = None;
                self.proton_install_rx = None;
                match res {
                    Ok(path) => {
                        self.notify(
                            format!("Installed {tag} to {}", crate::paths::scrub(&path.display().to_string())),
                            false,
                        );
                        self.refresh_discovery(ctx);
                    }
                    Err(e) => {
                        self.proton_error = Some(e.clone());
                        self.notify(e, true);
                    }
                }
            }
        }

        while let Ok((id, res)) = self.art_rx.try_recv() {
            self.art_inflight = self.art_inflight.saturating_sub(1);
            match res {
                Ok((w, h, rgba)) => {
                    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex = ctx.load_texture(format!("art:{id}"), color, egui::TextureOptions::LINEAR);
                    self.art.insert(id, ArtState::Ready(tex));
                }
                Err(_) => {
                    self.art.insert(id, ArtState::Missing);
                }
            }
        }
        // Take up the covers that were waiting for a free download slot.
        while self.art_inflight < MAX_ART_FETCH {
            let Some((key, name, appid, source_key)) = self.art_queue.pop_front() else {
                break;
            };
            if !matches!(self.art.get(&key), Some(ArtState::Loading)) {
                continue;
            }
            let api_key = self.s.steamgriddb_key.clone();
            self.start_cover(key, name, appid, source_key, &api_key, ctx);
        }

        while let Ok((id, res)) = self.hero_rx.try_recv() {
            match res {
                Ok((w, h, rgba)) => {
                    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex =
                        ctx.load_texture(format!("hero:{id}"), color, egui::TextureOptions::LINEAR);
                    self.hero.insert(id, ArtState::Ready(tex));
                }
                Err(_) => {
                    self.hero.insert(id, ArtState::Missing);
                }
            }
        }

        while let Ok((id, res)) = self.icon_rx.try_recv() {
            match res {
                Ok((w, h, rgba)) => {
                    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex =
                        ctx.load_texture(format!("icon:{id}"), color, egui::TextureOptions::LINEAR);
                    self.icons.insert(id, ArtState::Ready(tex));
                }
                Err(_) => {
                    self.icons.insert(id, ArtState::Missing);
                }
            }
        }

        while let Ok((id, res)) = self.logo_rx.try_recv() {
            match res {
                Ok((w, h, rgba)) => {
                    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex =
                        ctx.load_texture(format!("logo:{id}"), color, egui::TextureOptions::LINEAR);
                    self.logos.insert(id, ArtState::Ready(tex));
                }
                Err(_) => {
                    self.logos.insert(id, ArtState::Missing);
                }
            }
        }

        if let Some((_, _, at, _)) = &self.notice {
            if at.elapsed() > Duration::from_secs(7) {
                self.notice = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }

        self.step_shot(ctx);
    }

    fn handle_picked(&mut self, ctx: &egui::Context, target: Target, path: PathBuf) {
        match target {
            Target::AddExe => {
                let name = derive_game_name(&path);
                self.add_game(name, path, false);
            }
            Target::AddInstaller => {
                // An installer becomes a library entry with its own prefix and starts
                // immediately, so the setup runs and the entry stays around for a
                // repair pass or a second run if it needs one.
                let name = derive_game_name(&path);
                self.add_game(name, path, false);
                let id = self.selected.clone().unwrap_or_default();
                if !id.is_empty() {
                    self.play(&id, ctx);
                }
            }
            Target::AddNative => {
                let name = derive_game_name(&path);
                self.add_game(name, path, true);
            }
            Target::GamePrefix(id) => {
                if let Some(g) = self.lib.get_mut(&id) {
                    g.prefix = Some(path);
                    self.lib.save();
                }
            }
            Target::GameDir(id) => {
                if let Some(g) = self.lib.get_mut(&id) {
                    g.working_dir = Some(path);
                    self.lib.save();
                }
            }
            Target::OptiScalerPath => {
                self.s.optiscaler_path = path.display().to_string();
                self.s.save();
            }
            Target::LosslessDll => {
                self.s.lsfg_dll = path.display().to_string();
                self.s.save();
            }
            Target::PrefixesDir => {
                self.s.prefixes_dir = path.display().to_string();
                self.s.save();
            }
            Target::EpicBase => {
                if let Some(Modal::EpicInstall { base, .. }) = &mut self.modal {
                    *base = path.display().to_string();
                }
            }
            Target::EpicMoveBase => {
                if let Some(Modal::EpicMove { base, .. }) = &mut self.modal {
                    *base = path.display().to_string();
                }
            }
            Target::EpicPrefix => {
                if let Some(Modal::EpicInstall { prefix, .. }) = &mut self.modal {
                    *prefix = path.display().to_string();
                }
            }
            Target::ExportLog(id) => {
                if let Some((jid, j)) = &self.job {
                    if jid == &id {
                        let text = j.lock().unwrap().log.join("\n");
                        let _ = crate::paths::write_atomic(&path, text.as_bytes());
                        self.notify(format!("Saved log to {}", path.display()), false);
                    }
                }
            }
        }
    }

    fn step_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else {
            return;
        };
        if self.system.is_none() {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        // Shot mode: focus a Steam game so the header banner has real artwork to show.
        if shot.step == 0 {
            if let Some(id) = self
                .lib
                .games
                .iter()
                .find(|g| g.steam_appid.is_some())
                .map(|g| g.id.clone())
            {
                self.selected = Some(id);
            }
        }
        // Seed a realistic temporary library in shot mode if empty so screenshots show full UI.
        if self.lib.games.is_empty() && shot.step == 0 {
            let mut g1 = Game {
                id: "cyberpunk-2077".into(),
                name: "Cyberpunk 2077".into(),
                exe: PathBuf::from("/games/Cyberpunk 2077/bin/x64/Cyberpunk2077.exe"),
                offline: true,
                pinned: true,
                total_secs: 4 * 3600 + 25 * 60,
                last_played: Some(crate::paths::now_secs().saturating_sub(3600)),
                ..Game::default()
            };
            if let Some(sys) = &self.system {
                crate::tune::apply_recommended(&mut g1, sys, &self.s);
            }
            let mut g2 = Game {
                id: "elden-ring".into(),
                name: "ELDEN RING".into(),
                exe: PathBuf::from("/games/ELDEN RING/Game/eldenring.exe"),
                offline: true,
                total_secs: 12 * 3600,
                ..Game::default()
            };
            if let Some(sys) = &self.system {
                crate::tune::apply_recommended(&mut g2, sys, &self.s);
            }
            let g3 = Game {
                id: "hades-ii".into(),
                name: "Hades II".into(),
                exe: PathBuf::from("/games/Hades II/Ship/Hades2.exe"),
                offline: false,
                ..Game::default()
            };
            self.lib.games = vec![g1, g2, g3];
            self.selected = Some("cyberpunk-2077".into());
        }
        // A finished download in shot mode, so the screenshot shows the table with a row.
        if self.lib.downloads.is_empty() && shot.step == 0 {
            self.lib.downloads.push(crate::settings::Download {
                title: "ELDEN RING".into(),
                store: "Epic Games".into(),
                kind: "Install".into(),
                size: 50_114_682_880,
                finished: crate::paths::now_secs().saturating_sub(5400),
                added: 0,
                app_name: "EldenRing".into(),
                version: String::new(),
                platform: "Windows".into(),
                exe: None,
            });
        }
        // A waiting update, so the Queued table is not empty in the Downloads screenshot.
        if self.lib.queue.is_empty() && shot.step == 0 {
            self.lib.queue.push(crate::settings::Download {
                title: "Brotato".into(),
                store: "Epic Games".into(),
                kind: "Update".into(),
                added: crate::paths::now_secs().saturating_sub(600),
                app_name: "Boga".into(),
                version: "v1.2.0.5-7861ae5-win".into(),
                platform: "Windows".into(),
                ..Default::default()
            });
        }

        if shot.done.swap(false, std::sync::atomic::Ordering::SeqCst) {
            shot.step += 1;
            shot.sent = false;
            shot.wait = 4;
            let mut open_ask: Option<String> = None;
            let mut seed_transfer: Option<String> = None;
            match shot.step {
                1 => {
                    self.page = Page::Library;
                    self.tab = Tab::Tune;
                }
                2 => {
                    self.page = Page::Library;
                    self.tab = Tab::Launch;
                }
                3 => {
                    self.page = Page::Settings;
                    // A few stand-in releases so the manager's list (and its scrollbar) is
                    // visible in the screenshot without hitting the network.
                    if self.proton_releases.is_empty() {
                        let src = crate::proton_dl::Source::ProtonCachyOS;
                        self.proton_releases = (1..=7)
                            .map(|i| crate::proton_dl::Release {
                                source: src,
                                tag: format!("cachyos-10.0-2026110{i}-slr"),
                                asset_name: format!(
                                    "proton-cachyos-10.0-2026110{i}-slr-x86_64_v3.tar.xz"
                                ),
                                url: String::new(),
                                size: 300_000_000 + i as u64 * 1_048_576,
                            })
                            .collect();
                    }
                }
                4 => {
                    self.page = Page::BigPicture;
                    // Cover art loads on background threads; give it time to land and paint.
                    shot.wait = 150;
                }
                5 => {
                    self.page = Page::Epic;
                    // Do not open the sign-in dialog here: it is a real OS viewport
                    // (show_viewport_immediate), which blocks the update loop until it is
                    // closed, so the shot run would never reach page 06.
                    self.signin_frames = 0;
                    // `legendary list-games` is a subprocess taking seconds; wait for the list.
                    shot.wait = 300;
                }
                7 => {
                    self.page = Page::Epic;
                    // The install dialog works on the selected shelf game.
                    if self.epic_selected.is_none() {
                        self.epic_selected = self
                            .epic_games
                            .iter()
                            .find(|g| g.title.to_lowercase().contains("brotato"))
                            .or_else(|| self.epic_games.first())
                            .map(|g| g.app_name.clone());
                    }
                    // Drop the stand-in transfer from the previous step so the shelf is idle.
                    self.job = None;
                    self.job_meta = None;
                    self.progress = None;
                    // The install dialog: where the download goes and which prefix it will use.
                    open_ask = self.epic_games.first().map(|g| g.app_name.clone());
                    shot.wait = 30;
                }
                8 => {
                    // A transfer in progress on the Epic page, to show the live numbers there.
                    self.modal = None;
                    self.page = Page::Epic;
                    seed_transfer = self
                        .epic_selected
                        .clone()
                        .or_else(|| self.epic_games.first().map(|g| g.app_name.clone()));
                    shot.wait = 40;
                }
                6 => {
                    self.page = Page::Downloads;
                    // Seed a live transfer so the band shows real numbers, the way legendary's
                    // log would leave them: a stand-in job plus a replayed progress reading.
                    let job = jobs::Job::new(None);
                    jobs::stage(&job, "Updating Rocket League");
                    self.job = Some(("epic:Sugar".into(), job));
                    self.job_meta = Some(JobMeta {
                        title: "Rocket League®".into(),
                        store: "Epic Games".into(),
                        kind: "Update".into(),
                        app_name: "Sugar".into(),
                    });
                    self.progress = Some(crate::epic::Progress {
                        percent: 42.7,
                        downloaded: 3_298_000_000,
                        down_speed: 26.0 * 1024.0 * 1024.0,
                        write_speed: 61.3 * 1024.0 * 1024.0,
                        eta_secs: Some(421),
                        verifying: false,
                    });
                    shot.wait = 60;
                }
                _ => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            // Applying the deferred modal after the `shot` borrow ends keeps the borrow checker happy.
            if let Some(name) = open_ask {
                self.epic_ask_install(&name);
            }
            if let Some(name) = seed_transfer {
                let title = self.epic_title(&name).unwrap_or_else(|| name.clone());
                let job = jobs::Job::new(None);
                jobs::stage(&job, format!("Downloading {title}"));
                self.job = Some((format!("epic:{name}"), job));
                self.progress = Some(crate::epic::Progress {
                    percent: 37.4,
                    downloaded: 2_890_000_000,
                    down_speed: 24.6 * 1024.0 * 1024.0,
                    write_speed: 58.2 * 1024.0 * 1024.0,
                    eta_secs: Some(268),
                    verifying: false,
                });
                self.job_meta = Some(JobMeta {
                    title,
                    store: "Epic Games".into(),
                    kind: "Install".into(),
                    app_name: name,
                });
            }
            ctx.request_repaint();
            return;
        }

        // The Stores page asks legendary for build sizes on a thread; hold the frame until it has
        // them, otherwise the screenshot catches the spinner.
        if shot.step == 5 && shot.wait <= 1 {
            if let Some(app) = self.epic_selected.as_ref() {
                if self.epic_info_loading.as_deref() == Some(app.as_str()) {
                    shot.wait = 30;
                }
            }
        }
        if shot.wait > 0 {
            shot.wait -= 1;
            ctx.request_repaint();
            return;
        }
        if !shot.sent {
            let name = match shot.step {
                0 => "01-overview.png",
                1 => "02-tune.png",
                2 => "03-launch-isolation.png",
                3 => "04-settings.png",
                4 => "05-bigpicture.png",
                5 => "06-epic.png",
                6 => "07-downloads.png",
                7 => "08-epic-install.png",
                8 => "09-epic-download.png",
                _ => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            };
            let path = shot.dir.join(name);
            let _ = std::fs::create_dir_all(&shot.dir);
            let done = shot.done.clone();
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.size;
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for p in &img.pixels {
                        rgba.extend_from_slice(&[p.r(), p.g(), p.b(), p.a()]);
                    }
                    let _ = write_png(&path, w as u32, h as u32, &rgba);
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                    ctx2.request_repaint();
                }),
            ));
            shot.sent = true;
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::view::draw(self, ui);
    }
}

/// legendary's own failure sentence, when it printed one but still exited 0.
///
/// `legendary install` refuses titles that belong to another launcher by writing
/// `[cli] ERROR: The selected title has to be installed via a third-party store: ...`
/// and then exiting successfully, which used to be recorded as a finished download.
fn legend_printed_error(epic: bool, log: &[String]) -> Option<String> {
    if !epic {
        return None;
    }
    last_error_line(log)
}

/// The Epic account name the UI should show: a neutral label in streamer mode.
impl App {
    /// True when streamer mode is on and its "hide system specs" sub-option is ticked.
    pub fn specs_hidden(&self) -> bool {
        self.s.streamer_mode && self.s.hide_specs
    }
}

pub fn shown_account_label(app: &App) -> Option<String> {
    app.epic_account
        .clone()
        .map(|name| if app.s.streamer_mode { "Account".to_string() } else { name })
}

/// The last line a tool marked as an error, with its `[cli] ` prefix removed.
/// legendary prints one of these when an update check finds nothing to do.
fn log_says_up_to_date(log: &[String]) -> bool {
    log.iter().any(|line| {
        let l = line.to_lowercase();
        l.contains("up to date") || l.contains("nothing to do")
    })
}

fn last_error_line(log: &[String]) -> Option<String> {
    let line = log
        .iter()
        .rev()
        .find(|l| l.contains("ERROR") || l.contains("Error:"))?;
    let text = match line.split_once("] ") {
        Some((_, rest)) => rest,
        None => line.as_str(),
    };
    let text = text
        .trim()
        .trim_start_matches("ERROR:")
        .trim_start_matches("error:")
        .trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Guard for folder deletion: only inside the home folder or another drive mount, never
/// `/`, `$HOME` itself, or a shallow system path. Uninstall must not be able to wipe a
/// system directory because a library entry pointed at one.
/// The folder an uninstall deletes for a game Igloo manages itself.
///
/// Many games keep their exe a few levels down (`bin/x64`, Unreal's
/// `<Game>/Binaries/Win64`), and deleting only that folder left a broken half-install
/// behind, so the walk climbs out of binary folders to the game's own root.
pub fn install_root(g: &crate::settings::Game) -> PathBuf {
    if let Some(w) = g.working_dir.clone().filter(|p| p.is_dir()) {
        return w;
    }
    let Some(mut dir) = g.exe.parent().map(Path::to_path_buf) else {
        return crate::paths::home();
    };
    const BIN: [&str; 8] = ["bin", "x64", "x86", "win64", "win32", "binaries", "bin64", "bin32"];
    while let (Some(name), Some(parent)) = (dir.file_name(), dir.parent()) {
        if !BIN.contains(&name.to_string_lossy().to_ascii_lowercase().as_str()) {
            break;
        }
        dir = parent.to_path_buf();
    }
    // Unreal: <root>/<Game>/Binaries/Win64 has an Engine folder next to <Game>.
    if let Some(parent) = dir.parent() {
        if g.exe.components().any(|c| c.as_os_str().eq_ignore_ascii_case("binaries"))
            && parent.join("Engine").is_dir()
        {
            dir = parent.to_path_buf();
        }
    }
    dir
}

pub fn safe_to_delete(dir: &Path) -> bool {
    if dir.is_symlink() || !dir.is_dir() {
        return false;
    }
    let home = crate::paths::home();
    let depth = dir.components().count();
    let deep_enough = if dir.starts_with(&home) {
        // `$HOME/<name>` is too shallow; a game lives at least one folder deeper.
        depth >= home.components().count() + 2
    } else {
        depth >= 4
    };
    deep_enough && dir != home
}

fn derive_game_name(exe: &PathBuf) -> String {
    let stem = exe
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Game".into());
    let cleaned = stem
        .replace("-Win64-Shipping", "")
        .replace("_Win64_Shipping", "")
        .replace("-WinGDK-Shipping", "");
    if cleaned.len() >= 3 && !cleaned.eq_ignore_ascii_case("game") && !cleaned.eq_ignore_ascii_case("start") {
        return cleaned;
    }
    exe.parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(cleaned)
}

/// Minimal uncompressed/deflate-stored PNG writer (zero external crate bloat).
pub fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    let stride = w as usize * 4;
    for y in 0..h as usize {
        raw.push(0); // filter: None
        let row = &rgba[y * stride..(y + 1) * stride];
        raw.extend_from_slice(row);
    }

    // Zlib stored blocks (no compression needed for fast debug self-shots)
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let last = i + 1 == chunks.len();
        zlib.push(if last { 1 } else { 0 });
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, &png)
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_in = Vec::with_capacity(4 + data.len());
    crc_in.extend_from_slice(kind);
    crc_in.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::{install_root, log_says_up_to_date, safe_to_delete};
    use std::path::Path;

    #[test]
    fn uninstall_refuses_folders_it_must_not_delete() {
        // Root, a top-level mount and the home folder itself are never a game install.
        assert!(!safe_to_delete(Path::new("/")));
        assert!(!safe_to_delete(Path::new("/tmp")));
        assert!(!safe_to_delete(&crate::paths::home()));
        // A folder that does not exist is nothing to delete.
        assert!(!safe_to_delete(Path::new("/tmp/igloo-no-such-folder")));

        // A real folder deep enough to be a game install is allowed.
        let dir = std::env::temp_dir().join(format!("igloo-uninstall-test-{}/game", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(safe_to_delete(&dir));
        std::fs::remove_dir_all(dir.parent().unwrap()).ok();
    }

    #[test]
    fn a_third_party_store_refusal_is_a_failure_even_though_legendary_exits_0() {
        // Verbatim from `legendary install verdi` (Dragon Age: Inquisition), which
        // printed this and exited 0, leaving Igloo to record a download that never
        // happened.
        let log = vec![
            "[Core] INFO: Trying to re-use existing login session...".to_string(),
            "[cli] ERROR: The selected title has to be installed via a third-party store: The EA App"
                .to_string(),
            "[cli] INFO: For Origin games use \"legendary launch --origin verdi\" to activate"
                .to_string(),
        ];
        assert_eq!(
            super::legend_printed_error(true, &log).as_deref(),
            Some("The selected title has to be installed via a third-party store: The EA App")
        );
        // A clean run, and a non-Epic job (curl/tar), are not affected.
        assert_eq!(
            super::legend_printed_error(true, &["[cli] INFO: done".to_string()]),
            None
        );
        assert_eq!(super::legend_printed_error(false, &log), None);
    }

    #[test]
    fn spots_a_no_op_update_check() {
        // The two sentences legendary actually prints when there is nothing to download.
        let noop = vec![
            "[cli] INFO: Getting game list...".to_string(),
            "[cli] INFO: Download size is 0, the game is either already up to date or has not changed. Exiting...".to_string(),
        ];
        assert!(log_says_up_to_date(&noop));
        let other = vec!["[cli] INFO: Installed version is up to date, nothing to do.".to_string()];
        assert!(log_says_up_to_date(&other));
        let real_update = vec!["[cli] INFO: Downloading 1.2 GiB".to_string()];
        assert!(!log_says_up_to_date(&real_update));
        assert!(!log_says_up_to_date(&[]));
    }

    #[test]
    fn uninstall_climbs_out_of_binary_folders() {
        let root = std::env::temp_dir().join(format!("igloo-root-{}", std::process::id()));
        let cp = root.join("Cyberpunk 2077");
        std::fs::create_dir_all(cp.join("bin/x64")).unwrap();
        let ue = root.join("Stray");
        std::fs::create_dir_all(ue.join("Hk_project/Binaries/Win64")).unwrap();
        std::fs::create_dir_all(ue.join("Engine")).unwrap();
        let flat = root.join("Brotato");
        std::fs::create_dir_all(&flat).unwrap();
        let game = |exe: std::path::PathBuf| crate::settings::Game {
            exe,
            ..Default::default()
        };
        assert_eq!(install_root(&game(cp.join("bin/x64/Cyberpunk2077.exe"))), cp);
        assert_eq!(install_root(&game(ue.join("Hk_project/Binaries/Win64/Stray.exe"))), ue);
        assert_eq!(install_root(&game(flat.join("Brotato.exe"))), flat);
        std::fs::remove_dir_all(&root).ok();
    }
}
