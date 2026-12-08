//! Monochrome Noir-inspired UI: top bar, 310px sidebar library, detail view with instant
//! Play + 1-click Internet Kill Switch + Hardware Auto-Tune, and Settings.

use crate::app::{App, Filter, Modal, Page, Tab};
use crate::dialogs::{PickKind, Target};
use crate::icons::{self as ic, with};
use crate::optiscaler::ProxyDll;
use crate::runner::Method;
use crate::settings::Game;
use crate::theme::{self, card, primary, primary_large, row, secondary, section_title, small};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Vec2};

/// Room between the window edge and the page content. The game banner breaks out of it so it
/// runs edge to edge, the way a store page does.
const PAD_X: i8 = 28;
const PAD_Y: i8 = 22;

/// Cards that float over artwork (the Stores game page): dark but not solid, so the backdrop
/// carries through instead of reading as two black slabs on top of the picture.
const GLASS: Color32 = Color32::from_rgba_premultiplied(10, 10, 11, 150);
/// Hairline for the same cards: white at low alpha, so it picks up the art behind it.
const GLASS_LINE: Color32 = Color32::from_rgba_premultiplied(42, 42, 42, 150);

pub fn draw(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    app.poll(&ctx);

    // Open in the middle of the screen. Window managers often place a new window at the
    // top-left corner; the monitor size is only known after the first frame, so this
    // retries until it is available and then never moves the window again (the user can
    // drag it wherever they like afterwards).
    // Open in the middle of the monitor.
    //
    // The window manager owns the frame: it decorates the window a few frames after it
    // is mapped, it interprets a requested position as the frame's corner, and it may
    // apply its own offset. So this does not trust a single request. It waits until the
    // frame size has stopped changing, asks for the centred position, then measures where
    // the window actually ended up and cancels the difference. Once it is within a pixel
    // the loop stops for good, so a later drag stays put.
    if !app.centered {
        let info = ctx.input(|i| (i.viewport().monitor_size, i.viewport().outer_rect));
        if let (Some(mon), Some(outer)) = info {
            let size = outer.size();
            let ideal = egui::pos2((mon.x - size.x) * 0.5, (mon.y - size.y) * 0.5);
            if app.center_wait > 0 {
                app.center_wait -= 1;
            } else if app.center_request.is_none() {
                // Wait for the decoration to settle: three frames with an unchanged
                // frame size. Before that the "centre" would be computed from the wrong
                // height and the window lands a titlebar off.
                if app.center_size == Some(size) {
                    app.center_stable += 1;
                } else {
                    app.center_size = Some(size);
                    app.center_stable = 0;
                }
                if app.center_stable >= 3 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(ideal));
                    app.center_request = Some(ideal);
                    app.center_wait = 6;
                    app.center_tries = 1;
                }
            } else {
                let asked = app.center_request.unwrap_or(ideal);
                let err = outer.min - asked;
                if err.length() <= 1.0 || app.center_tries >= 3 {
                    app.centered = true;
                } else {
                    let want = ideal - err;
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(want));
                    app.center_request = Some(want);
                    app.center_wait = 6;
                    app.center_tries += 1;
                }
            }
        }
    }

    // F11 is the window's fullscreen switch, the way every desktop app does it, so it
    // works on any page. Big Picture (the console view) moved to F10 to make room.
    if ui.input(|i| i.key_pressed(egui::Key::F11)) {
        let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
    }
    if ui.input(|i| i.key_pressed(egui::Key::F10)) {
        app.page = if app.page == Page::BigPicture {
            Page::Library
        } else {
            Page::BigPicture
        };
    }

    if app.page == Page::BigPicture {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(30, 24)),
            )
            .show(ui, |ui| big_picture(app, ui));
        modals(app, &ctx);
        return;
    }

    top_bar(app, ui);
    if app.page == Page::Library {
        sidebar(app, ui);
    }

    egui::CentralPanel::default_margins()
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(Margin::symmetric(PAD_X, PAD_Y)),
        )
        .show(ui, |ui| {
            if let Some((msg, err, _, page)) = app.notice.clone() {
                // A notice belongs to the section whose button raised it; it must
                // not follow the user into other pages.
                if page == app.page {
                    notice_banner(app, ui, &msg, err);
                    ui.add_space(10.0);
                }
            }
            match app.page {
                Page::Library => library_detail(app, ui),
                Page::Epic => epic_page(app, ui),
                Page::Downloads => downloads_page(app, ui),
                Page::Settings => settings_page(app, ui),
                Page::BigPicture => {}
            }
        });

    modals(app, &ctx);
    epic_signin_viewport(app, &ctx);
}

/// The Epic sign-in dialog as a real separate OS window (not an in-app egui window):
/// it opens centered over the main window and carries the normal system title bar,
/// which is what the user asked for after the egui window frame looked off.
fn epic_signin_viewport(app: &mut App, ctx: &egui::Context) {
    if !app.signin_open {
        return;
    }
    let builder = {
        let mut b = egui::ViewportBuilder::default()
            .with_title("Sign in to Epic Games")
            .with_inner_size(egui::vec2(540.0, 350.0))
            // Take focus when it opens, or it lands under the main window.
            .with_active(true);
        if let Some(p) = app.signin_pos {
            b = b.with_position(p);
        }
        b
    };
    let app2 = &mut *app;
    let ctx2 = ctx.clone();
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("epic-signin"),
        builder,
        |ui, _class| {
            if ui.input(|i| i.viewport().close_requested()) {
                app2.signin_open = false;
            }
            // Paint the whole window first. The viewport root Ui can end at the last
            // widget, which used to leave a pure-black strip below the content.
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(4000.0));
            ui.painter_at(full).rect_filled(full, 0.0, theme::BG);

            // Margins and a tighter layout: the system title bar already carries the
            // window name, so no in-content heading.
            egui::Frame::new()
                .inner_margin(egui::Margin::same(24))
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width());
                    if app2.epic_auth_rx.is_some() {
                        // The automatic legendary webview login is running: it opens
                        // its own window and finishes by itself.
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                egui::RichText::new("Waiting for the login window…")
                                    .size(15.0)
                                    .color(theme::HEAD),
                            );
                        });
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(small(
                            "Sign in inside the window that just opened (or your default \
                             browser). Igloo picks the login up automatically when it is \
                             done. Nothing is bought or downloaded by signing in.",
                        )).wrap(),
                        );
                    } else {
                        ui.add(egui::Label::new(small(
                            "The sign-in page opens in your browser, like a store's own \
                             website. After logging in, that page shows a JSON snippet; \
                             copy all of it and paste it here. Igloo keeps the login in \
                             legendary's own folder, and nothing is bought or downloaded \
                             by signing in.",
                        )).wrap(),
                        );
                    }
                    ui.add_space(14.0);
                    if ui
                        .add(secondary(&with(ic::GLOBE, "Open the sign-in page")))
                        .clicked()
                    {
                        match crate::dialogs::open(crate::epic::LOGIN_URL) {
                            Ok(()) => {}
                            Err(e) => app2.notify(e, true),
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(small(format!(
                        "If nothing opens: {}",
                        crate::epic::LOGIN_URL
                    )));
                    ui.add_space(14.0);
                    ui.label(
                        egui::RichText::new("Sign-in code")
                            .family(theme::semibold())
                            .size(15.0)
                            .color(theme::HEAD),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut app2.signin_paste)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(ui.available_width() - 2.0),
                    );
                    ui.add_space(4.0);
                    ui.label(small(
                        "The whole JSON snippet works too, and a link holding the code.",
                    ));
                    ui.add_space(16.0);
                    if ui
                        .add_enabled(
                            !app2.signin_paste.trim().is_empty(),
                            primary(&with(ic::USER_CIRCLE, "Finish sign in")),
                        )
                        .clicked()
                    {
                        let paste = app2.signin_paste.clone();
                        app2.epic_finish_signin(paste, &ctx2);
                    }
                });
            // The window manager remembers its own geometry for this window, which used
            // to leave a black strip below the content. Size it once, on the second
            // frame (the window must exist first), and then leave it alone: a per-frame
            // resize command made dragging the window jumpy.
            app2.signin_frames += 1;
            if app2.signin_frames == 2 {
                let need = (ui.min_rect().height() + 48.0).max(200.0);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(
                    egui::vec2(540.0, need),
                ));
            }
        },
    );
}

fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::top("top_bar")
        .exact_size(50.0)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(theme::PANEL)
                .inner_margin(Margin::symmetric(18, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let mark = app.logo_texture(ui.ctx());
                let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                ui.painter().image(
                    mark.id(),
                    r,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                ui.label(theme::bold("Igloo").size(17.0));
                ui.add_space(10.0);

                for (p, icon, label) in [
                    (Page::Library, ic::LIBRARY, "Library"),
                    (Page::Epic, ic::STOREFRONT, "Stores"),
                    (Page::Downloads, ic::DOWNLOAD, "Downloads"),
                    (Page::Settings, ic::GEAR, "Settings"),
                ] {
                    let active = app.page == p;
                    let btn = egui::Button::new(
                        RichText::new(with(icon, label))
                            .color(if active { theme::HEAD } else { theme::MUTED }),
                    )
                    .fill(if active { theme::RAISED } else { Color32::TRANSPARENT })
                    .stroke(if active {
                        Stroke::new(1.0, theme::LINE)
                    } else {
                        Stroke::NONE
                    })
                    .min_size(Vec2::new(0.0, 32.0));
                    if ui.add(btn).clicked() {
                        app.page = p;
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Console mode lives behind this menu: as a nav tab it was too easy to open
                    // by accident, and it takes over the whole window.
                    let more = ui
                        .add(
                            egui::Button::new(RichText::new(ic::MORE).color(theme::TEXT))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::new(1.0, theme::LINE))
                                .min_size(Vec2::new(34.0, 32.0)),
                        )
                        .on_hover_text("More");
                    egui::Popup::menu(&more).show(|ui| {
                        ui.set_min_width(210.0);
                        if ui
                            .button(with(ic::CONTROLLER, "Big Picture"))
                            .on_hover_text("Console mode, made for a controller or a couch · F10")
                            .clicked()
                        {
                            app.page = Page::BigPicture;
                            ui.close();
                        }
                    });
                    if let Some((jid, j)) = &app.job {
                        let running = j.lock().unwrap().running;
                        if running {
                            let name = app
                                .job_meta
                                .as_ref()
                                .map(|m| m.title.clone())
                                .or_else(|| app.lib.get(jid).map(|g| g.name.clone()))
                                .unwrap_or_else(|| "Game".into());
                            if ui.add(secondary(&with(ic::STOP, &format!("Stop {name}")))).clicked() {
                                app.stop_running();
                            }
                            ui.spinner();
                        }
                    } else if let Some(sys) = &app.system {
                        if app.specs_hidden() {
                            ui.label(small("System specs hidden"));
                        } else {
                            let gpu = sys
                                .main_gpu()
                                .map(|g| crate::system::short_hw_name(&g.name))
                                .unwrap_or_else(|| "Linux".into());
                            let sync = if sys.ntsync { "ntsync" } else { "fsync" };
                            let hz = app.s.effective_hz(sys);
                            ui.label(small(format!("{gpu} · {hz} Hz · {sync}")));
                        }
                    }
                });
            });
        });
}

/// Console-style, keyboard-driven grid, in the spirit of a console UI. Arrow keys or
/// WASD move the focus, Enter or a double-click launches, F10 or Esc returns to the library
/// (F11 stays the window's fullscreen switch here too).
fn big_picture(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();

    ui.horizontal(|ui| {
        let mark = app.logo_texture(&ctx);
        let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
        ui.painter().image(
            mark.id(),
            r,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.add_space(2.0);
        ui.label(theme::bold("Big Picture").size(22.0));
        ui.add_space(6.0);
        ui.label(small(
            "Console mode · arrows or WASD to move · Enter to play · F10 or Esc to exit",
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(secondary(&with(ic::X, "Exit"))).clicked() {
                app.page = Page::Library;
            }
        });
    });
    ui.add_space(18.0);

    let mut games: Vec<Game> = app.lib.games.clone();
    games.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.name.cmp(&b.name)));

    if games.is_empty() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(theme::bold("No games yet").size(20.0));
            ui.add_space(4.0);
            ui.label(small("Add or import games in the library, then come back here."));
            ui.add_space(14.0);
            if ui.add(primary(&with(ic::LIBRARY, "Back to library"))).clicked() {
                app.page = Page::Library;
            }
        });
        return;
    }
    if app.bp_focus >= games.len() {
        app.bp_focus = 0;
    }

    let card_w = 196.0;
    let gap = 16.0;
    let cols = (((ui.available_width() + gap) / (card_w + gap)).floor() as usize).max(1);
    let cover_h = card_w * 1.35;
    let card_h = cover_h + 42.0;

    // Keyboard navigation, resolved before drawing so focus tracks the same frame.
    let mut moved = false;
    let mut launch: Option<String> = None;
    let mut exit = false;
    ui.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            exit = true;
        }
        let f = app.bp_focus;
        let last = games.len() - 1;
        if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::D) {
            app.bp_focus = (f + 1).min(last);
            moved = true;
        }
        if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::A) {
            app.bp_focus = f.saturating_sub(1);
            moved = true;
        }
        if i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::S) {
            app.bp_focus = (f + cols).min(last);
            moved = true;
        }
        if i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::W) {
            app.bp_focus = f.saturating_sub(cols);
            moved = true;
        }
        if i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space) {
            launch = Some(games[app.bp_focus].id.clone());
        }
    });
    if exit {
        app.page = Page::Library;
        return;
    }

    let grid_h = (ui.available_height() - 84.0).max(140.0);
    let mut clicked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("big_picture_grid")
        .max_height(grid_h)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
            for (row_i, row) in games.chunks(cols).enumerate() {
                ui.horizontal(|ui| {
                    for (col_i, g) in row.iter().enumerate() {
                        let idx = row_i * cols + col_i;
                        let sel = idx == app.bp_focus;
                        let resp = bp_card(app, ui, g, sel, card_w, cover_h, card_h, &ctx);
                        if sel && moved {
                            resp.scroll_to_me(Some(Align::Center));
                        }
                        if resp.clicked() {
                            clicked = Some(idx);
                        }
                        if resp.double_clicked() {
                            launch = Some(g.id.clone());
                        }
                    }
                });
            }
        });
    if let Some(i) = clicked {
        app.bp_focus = i;
    }
    if app.bp_focus >= games.len() {
        app.bp_focus = 0;
    }

    // Focus bar: the highlighted game's name plus the two things you actually reach for.
    ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
        let g = games[app.bp_focus].clone();
        let running = app.is_running(Some(&g.id));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(theme::bold(&g.name).size(18.0));
            let runtime = if g.native { "Native" } else { "Proton" };
            let store = if !g.source.is_empty() && g.source != "Manual" {
                format!(" · {}", g.source)
            } else {
                String::new()
            };
            ui.label(small(format!("{runtime}{store}")));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if running {
                    with(ic::STOP, "Stop")
                } else {
                    with(ic::PLAY, "Play")
                };
                let btn = if running {
                    theme::secondary_large(&label)
                } else {
                    primary_large(&label)
                };
                if ui.add(btn).clicked() {
                    if running {
                        app.stop_running();
                    } else {
                        launch = Some(g.id.clone());
                    }
                }
                ui.add_space(4.0);
                let (net, tip) = if g.offline {
                    (
                        theme::active_pill_large(&with(ic::WIFI_SLASH, "Internet: Blocked")),
                        "Internet is blocked for this game. Click to allow it.",
                    )
                } else {
                    (
                        theme::secondary_large(&with(ic::GLOBE, "Internet: Allowed")),
                        "Internet is allowed. Click to block all network access for this game.",
                    )
                };
                if ui.add(net).on_hover_text(tip).clicked() {
                    app.toggle_offline(&g.id);
                }
            });
        });
    });

    if let Some(id) = launch {
        app.play(&id, &ctx);
    }
}

/// One cover tile in the Big Picture grid.
#[allow(clippy::too_many_arguments)]
fn bp_card(
    app: &mut App,
    ui: &mut egui::Ui,
    g: &Game,
    selected: bool,
    w: f32,
    cover_h: f32,
    card_h: f32,
    ctx: &egui::Context,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, card_h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    let cover = egui::Rect::from_min_size(rect.min, Vec2::new(w, cover_h));

    painter.rect_filled(rect, 10.0, theme::CARD);
    painter.rect_filled(cover, 10.0, theme::WELL);

    app.ensure_art(&g.id, ctx);
    match app.art.get(&g.id) {
        Some(crate::app::ArtState::Ready(tex)) => {
            painter.add(egui::Shape::image(
                tex.id(),
                cover,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            ));
        }
        _ => {
            let letter: String = g
                .name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_ascii_uppercase().to_string())
                .unwrap_or_else(|| "?".into());
            painter.text(
                cover.center(),
                egui::Align2::CENTER_CENTER,
                letter,
                egui::FontId::new(68.0, theme::semibold()),
                theme::LINE,
            );
        }
    }

    let name_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 12.0, cover.bottom()),
        egui::pos2(rect.right() - 12.0, rect.bottom()),
    );
    painter.text(
        name_rect.left_center(),
        egui::Align2::LEFT_CENTER,
        &g.name,
        egui::FontId::proportional(14.0),
        if selected { theme::HEAD } else { theme::TEXT },
    );
    if g.offline {
        painter.text(
            name_rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            ic::WIFI_SLASH,
            egui::FontId::proportional(13.0),
            theme::MUTED,
        );
    }

    if selected {
        painter.rect_stroke(
            rect,
            10.0,
            Stroke::new(2.0, theme::WHITE),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        painter.rect_stroke(
            rect,
            10.0,
            Stroke::new(1.0, theme::LINE),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

fn sidebar(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    egui::Panel::left("library_sidebar")
        .exact_size(300.0)
        .resizable(false)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(theme::PANEL)
                .inner_margin(Margin::same(14)),
        )
        .show(ui, |ui| {
            // Search box (aligned height with clear button)
            ui.horizontal(|ui| {
                let clear_w = if app.search.is_empty() { 0.0 } else { 34.0 };
                ui.add_sized(
                    [ui.available_width() - clear_w, 30.0],
                    egui::TextEdit::singleline(&mut app.search)
                        .hint_text(format!("{}  Search games…", ic::SEARCH)),
                );
                if !app.search.is_empty()
                    && ui.add_sized([28.0, 30.0], secondary(ic::X)).clicked()
                {
                    app.search.clear();
                }
            });
            ui.add_space(6.0);

            // One filter button across the sidebar: the funnel opens a menu that holds
            // the offline filter and one entry per store; the label shows what is on.
            let current = match app.filter {
                Filter::All => "All games".to_string(),
                Filter::Offline => "Offline".to_string(),
                f => f.store_label().unwrap_or_default().to_string(),
            };
            let filter_resp = ui.add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new(
                    RichText::new(with(ic::FILTER, &current))
                        .small()
                        .color(theme::MUTED),
                )
                .fill(theme::RAISED)
                .stroke(Stroke::NONE),
            );
            filter_resp.clone().on_hover_text("Filter the library");
            egui::Popup::menu(&filter_resp).show(|ui| {
                ui.set_min_width(140.0);
                if ui.button("All games").clicked() {
                    app.filter = Filter::All;
                    ui.close();
                }
                if ui.button("Offline only").clicked() {
                    app.filter = Filter::Offline;
                    ui.close();
                }
                ui.separator();
                for f in [
                    Filter::Steam,
                    Filter::Epic,
                    Filter::Heroic,
                    Filter::Lutris,
                    Filter::Faugus,
                    Filter::Manual,
                ] {
                    let label = f.store_label().unwrap_or_default();
                    // The real store mark where one is embedded, aspect-fit into a
                    // 16 px box; a glyph otherwise.
                    let btn = match app.brand_texture(ui.ctx(), label) {
                        Some(tex) => {
                            let sz = tex.size_vec2();
                            let s = 16.0 / sz.x.max(sz.y);
                            egui::Button::image_and_text(
                                egui::Image::new((tex.id(), sz * s)).tint(theme::MUTED),
                                label,
                            )
                        }
                        None => egui::Button::new(with(ic::store_icon(label), label)),
                    };
                    if ui.add(btn).clicked() {
                        app.filter = f;
                        ui.close();
                    }
                }
            });
            ui.add_space(8.0);

            // Game list + bottom Add bar
            let bottom_h = 42.0;
            let list_h = (ui.available_height() - bottom_h).max(80.0);
            egui::ScrollArea::vertical()
                .max_height(list_h)
                .show(ui, |ui| {
                    let q = app.search.trim().to_ascii_lowercase();
                    let mut games: Vec<Game> = app
                        .lib
                        .games
                        .iter()
                        .filter(|g| match app.filter {
                            Filter::All => true,
                            Filter::Offline => g.offline,
                            // Store filters key off the same string the meta line shows.
                            f => {
                                let store = f.store_label().unwrap_or_default();
                                g.source.eq_ignore_ascii_case(store)
                            }
                        })
                        .filter(|g| q.is_empty() || g.name.to_ascii_lowercase().contains(&q))
                        .cloned()
                        .collect();
                    games.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.name.cmp(&b.name)));

                    if games.is_empty() {
                        ui.add_space(20.0);
                        ui.label(small(if app.lib.games.is_empty() {
                            "No games yet. Add a Windows .exe, native binary, or import from Steam/Heroic below."
                        } else {
                            "No games match this filter."
                        }));
                    } else {
                        for g in &games {
                            sidebar_row(app, ui, g);
                            ui.add_space(2.0);
                        }
                    }
                });

            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let import_w = 36.0;
                    let w = ((ui.available_width() - import_w - 12.0) * 0.5).max(70.0);
                    // Faugus-style: the button opens a menu, one entry per thing a Windows
                    // .exe can be. An installer gets its own prefix and runs immediately;
                    // a plain exe joins the library ready to play.
                    let exe_resp = ui
                        .add_sized([w, 32.0], primary(&with(ic::PLUS, ".exe")))
                        .on_hover_text("Run a Windows installer or add a Windows game (.exe)");
                    egui::Popup::menu(&exe_resp).show(|ui| {
                        ui.set_min_width(210.0);
                        if ui
                            .button(with(ic::ROCKET, "Run an installer"))
                            .on_hover_text(
                                "Pick a setup .exe. It runs at once in its own prefix; \
                                 the entry stays in the sidebar if it needs another run.",
                            )
                            .clicked()
                        {
                            app.pick(
                                Target::AddInstaller,
                                PickKind::File,
                                "Choose installer executable (.exe)",
                                Some(("Windows executable", &["exe"])),
                                None,
                                &ctx,
                            );
                            ui.close();
                        }
                        if ui
                            .button(with(ic::CONTROLLER, "Run an .exe"))
                            .on_hover_text(
                                "Add a Windows game to the sidebar and run it via Proton/umu-run.",
                            )
                            .clicked()
                        {
                            app.pick(
                                Target::AddExe,
                                PickKind::File,
                                "Choose Windows game executable (.exe)",
                                Some(("Windows executable", &["exe"])),
                                None,
                                &ctx,
                            );
                            ui.close();
                        }
                    });
                    if ui
                        .add_sized([w, 32.0], secondary(&with(ic::PLUS, "Native")))
                        .on_hover_text("Add a native Linux game executable")
                        .clicked()
                    {
                        app.pick(
                            Target::AddNative,
                            PickKind::File,
                            "Choose native Linux executable",
                            None,
                            None,
                            &ctx,
                        );
                    }
                    let import_resp = ui
                        .add_sized([import_w, 32.0], secondary(ic::DOWNLOAD))
                        .on_hover_text("Import games from a launcher");
                    egui::Popup::menu(&import_resp).show(|ui| {
                        ui.set_min_width(190.0);
                        let sources = crate::importer::Source::installed();
                        if sources.is_empty() {
                            ui.add_enabled(
                                false,
                                egui::Button::new(with(ic::WARNING, "No launchers found")),
                            );
                            return;
                        }
                        if sources.len() > 1 {
                            if ui.button(with(ic::GLOBE, "All launchers")).clicked() {
                                app.import_stores_now();
                                ui.close();
                            }
                            ui.separator();
                        }
                        for src in sources {
                            let label = src.label();
                            let btn = match app.brand_texture(ui.ctx(), label) {
                                Some(tex) => {
                                    let sz = tex.size_vec2();
                                    let s = 16.0 / sz.x.max(sz.y);
                                    egui::Button::image_and_text(
                                        egui::Image::new((tex.id(), sz * s)).tint(theme::MUTED),
                                        label,
                                    )
                                }
                                None => egui::Button::new(with(ic::DOWNLOAD, label)),
                            };
                            if ui.add(btn).clicked() {
                                app.import_from(src);
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
}

fn sidebar_row(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let selected = app.selected.as_deref() == Some(g.id.as_str());
    let running = app.is_running(Some(&g.id));
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);

    if selected {
        painter.rect_filled(rect, 6.0, theme::RAISED);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 9.0), Vec2::new(3.0, 26.0)),
            1.5,
            theme::WHITE,
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, 6.0, theme::CARD);
    }

    let icon = if running {
        ic::PULSE
    } else if g.native {
        ic::DESKTOP
    } else {
        ic::CONTROLLER
    };
    let icon_color = if selected || running {
        theme::HEAD
    } else {
        theme::MUTED
    };
    let mut text_left = if app.s.fetch_icons { 50.0 } else { 36.0 };
    // Opt-in: a real square icon instead of the generic controller/monitor glyph.
    if app.s.fetch_icons {
        app.ensure_icon(&g.id, ui.ctx());
        let irect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 20.0, rect.center().y),
            Vec2::splat(24.0),
        );
        match app.icons.get(&g.id) {
            Some(crate::app::ArtState::Ready(tex)) => {
                painter.rect_filled(irect, egui::CornerRadius::same(5), theme::WELL);
                painter.add(egui::Shape::image(
                    tex.id(),
                    irect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    if selected {
                        Color32::WHITE
                    } else {
                        Color32::from_white_alpha(210)
                    },
                ));
                text_left = 50.0;
            }
            Some(crate::app::ArtState::Loading) => {
                painter.rect_filled(irect, egui::CornerRadius::same(5), theme::WELL);
                text_left = 50.0;
            }
            _ => {
                painter.text(
                    rect.left_center() + Vec2::new(12.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    icon,
                    egui::FontId::proportional(15.5),
                    icon_color,
                );
            }
        }
    } else {
        painter.text(
            rect.left_center() + Vec2::new(12.0, 0.0),
            egui::Align2::LEFT_CENTER,
            icon,
            egui::FontId::proportional(15.5),
            icon_color,
        );
    }

    let mut right_w: f32 = 10.0;
    if g.pinned {
        painter.text(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            ic::PIN,
            egui::FontId::proportional(13.0),
            if selected { theme::HEAD } else { theme::MUTED },
        );
        right_w = 28.0;
    }

    let name_rect = egui::Rect::from_min_max(
        rect.min + Vec2::new(text_left, 5.0),
        egui::pos2(rect.right() - right_w, rect.top() + 24.0),
    );
    let name_text = RichText::new(&g.name)
        .size(14.0)
        .family(theme::semibold())
        .color(if selected { theme::HEAD } else { theme::TEXT });
    let name_galley = egui::WidgetText::from(name_text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        name_rect.width().max(20.0),
        egui::TextStyle::Body,
    );
    painter
        .with_clip_rect(name_rect)
        .galley(name_rect.min, name_galley, theme::TEXT);

    let runtime = if g.native { "Native" } else { "Proton" };
    let store = if !g.source.is_empty() && g.source != "Manual" {
        format!(" · {}", g.source)
    } else {
        String::new()
    };
    let net = if g.offline { " · Offline" } else { "" };
    let run = if running { " · Running" } else { "" };
    let meta = format!("{runtime}{store}{net}{run}");
    let meta_rect = egui::Rect::from_min_max(
        rect.min + Vec2::new(text_left, 24.0),
        rect.max - Vec2::new(right_w, 3.0),
    );
    // A native Linux game gets the penguin ahead of its runtime, aligned to the small text.
    // A Windows game gets the four-pane flag in the same slot, so rows stay in step.
    let mut meta_x = meta_rect.left();
    {
        let backdrop = if selected {
            theme::RAISED
        } else if resp.hovered() {
            theme::CARD
        } else {
            theme::BG
        };
        let (mark_w, mark_h) = if g.native { (9.5, 12.5) } else { (12.0, 12.0) };
        let mark = egui::Rect::from_min_size(
            egui::pos2(meta_x, meta_rect.top() + (12.5 - mark_h) * 0.5 - 0.5),
            egui::vec2(mark_w, mark_h),
        );
        if g.native {
            ic::paint_tux(&painter, mark, theme::MUTED, backdrop);
        } else {
            let win = app.win_texture(ui.ctx());
            painter.image(
                win.id(),
                mark,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                theme::MUTED,
            );
        }
        meta_x += mark_w + 5.0;
    }
    let meta_galley = painter.layout_no_wrap(
        meta,
        egui::FontId::proportional(11.5),
        theme::MUTED,
    );
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            egui::pos2(meta_x, meta_rect.top()),
            meta_rect.max,
        ))
        .galley(egui::pos2(meta_x, meta_rect.top()), meta_galley, theme::MUTED);

    if resp.clicked() {
        app.select(g.id.clone());
    }

    resp.context_menu(|ui| {
        ui.set_min_width(185.0);
        let ctx = ui.ctx().clone();
        if running {
            if ui.button(with(ic::STOP, "Stop")).clicked() {
                app.stop_running();
                ui.close();
            }
        } else if ui.button(with(ic::PLAY, "Play")).clicked() {
            app.select(g.id.clone());
            app.play(&g.id, &ctx);
            ui.close();
        }
        let pin_label = if g.pinned { "Unpin game" } else { "Pin to top" };
        let pin_icon = if g.pinned { ic::PIN_OFF } else { ic::PIN };
        if ui.button(with(pin_icon, pin_label)).clicked() {
            if let Some(gm) = app.lib.get_mut(&g.id) {
                gm.pinned = !gm.pinned;
                app.lib.save();
            }
            ui.close();
        }
        let net_label = if g.offline {
            with(ic::GLOBE, "Allow internet")
        } else {
            with(ic::WIFI_SLASH, "Block internet")
        };
        if ui.button(net_label).clicked() {
            app.toggle_offline(&g.id);
            ui.close();
        }
        // Start-menu shortcut for the game: create/remove as a pair.
        let shortcut_label = if crate::desktop::game_shortcut_exists(&g.id) {
            with(ic::TRASH, "Remove start-menu shortcut")
        } else {
            with(ic::DESKTOP, "Add to start menu")
        };
        if ui.button(shortcut_label).clicked() {
            let res = if crate::desktop::game_shortcut_exists(&g.id) {
                crate::desktop::remove_game_shortcut(&g.id)
            } else {
                crate::desktop::install_game_shortcut(&g.name, &g.id)
            };
            match res {
                Ok(()) => {
                    app.notify(
                        if crate::desktop::game_shortcut_exists(&g.id) {
                            format!("Added {} to your start menu.", g.name)
                        } else {
                            format!("Removed the {} shortcut.", g.name)
                        },
                        false,
                    );
                }
                Err(e) => app.notify(e, true),
            }
            ui.close();
        }
        ui.separator();
        let dir = g.effective_working_dir();
        if dir.is_dir() && ui.button(with(ic::FOLDER, "Open file location")).clicked() {
            app.open_path(&dir);
            ui.close();
        }
        if !g.native {
            let pfx = g.effective_prefix(&app.s);
            if pfx.is_dir() && ui.button(with(ic::FOLDER, "Open Wine prefix")).clicked() {
                app.open_path(&pfx);
                ui.close();
            }
        }
        ui.separator();
        if ui.button(with(ic::TRASH, "Uninstall…")).clicked() {
            app.modal = Some(Modal::Uninstall(g.id.clone()));
            ui.close();
        }
        if ui.button(with(ic::MINUS, "Remove from library…")).clicked() {
            app.modal = Some(Modal::Remove(g.id.clone()));
            ui.close();
        }
    });
}

fn notice_banner(app: &mut App, ui: &mut egui::Ui, msg: &str, error: bool) {
    egui::Frame::new()
        .fill(theme::RAISED)
        .stroke(Stroke::new(
            1.0,
            if error { theme::WHITE } else { theme::LINE },
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if error { ic::WARNING } else { ic::CHECK })
                        .color(theme::HEAD),
                );
                ui.add(egui::Label::new(RichText::new(msg).color(theme::HEAD)).wrap());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(ic::X).clicked() {
                        app.notice = None;
                    }
                });
            });
        });
}

/// A soft linear gradient across `rect`: `a` at the top (or left) edge, `b` at the bottom
/// (or right). Used for the banner's vignette so it sinks into the page instead of sitting on it.
fn gradient(p: &egui::Painter, rect: egui::Rect, down: bool, a: Color32, b: Color32) {
    if !rect.is_positive() {
        return;
    }
    let mut m = egui::Mesh::default();
    let i = m.vertices.len() as u32;
    if down {
        m.colored_vertex(rect.left_top(), a);
        m.colored_vertex(rect.right_top(), a);
        m.colored_vertex(rect.left_bottom(), b);
        m.colored_vertex(rect.right_bottom(), b);
    } else {
        m.colored_vertex(rect.left_top(), a);
        m.colored_vertex(rect.right_top(), b);
        m.colored_vertex(rect.left_bottom(), a);
        m.colored_vertex(rect.right_bottom(), b);
    }
    m.add_triangle(i, i + 1, i + 2);
    m.add_triangle(i + 1, i + 3, i + 2);
    p.add(egui::Shape::mesh(m));
}

/// Shortens `text` with an ellipsis so it never runs past `max_w`, instead of being cut mid-letter
/// at the edge of the banner.
/// Cuts a long blurb at a word boundary so a store description cannot run for pages.
fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    if let Some(cut) = out.rfind(' ') {
        out.truncate(cut);
    }
    out.push('…');
    out
}

fn fit_text(p: &egui::Painter, text: &str, font: egui::FontId, max_w: f32) -> String {
    let galley = p.layout_no_wrap(text.to_string(), font.clone(), theme::TEXT);
    if galley.size().x <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut probe: String = chars.iter().collect();
        probe.push('…');
        if p.layout_no_wrap(probe.clone(), font.clone(), theme::TEXT).size().x <= max_w {
            return probe;
        }
    }
    String::new()
}

fn library_detail(app: &mut App, ui: &mut egui::Ui) {
    let Some(g) = app.selected_game().cloned() else {
        empty_library(app, ui);
        return;
    };

    // Header: a wide banner with the title over it, like a store page. Until the artwork
    // arrives (or for games with none), the compact header keeps the page usable.
    app.ensure_art(&g.id, ui.ctx());
    app.ensure_hero(&g.id, ui.ctx());
    app.ensure_logo(&g.id, ui.ctx());
    app.ensure_anticheat(ui.ctx());
    if let Some(appid) = g.steam_appid {
        app.ensure_protondb(appid, ui.ctx());
    }
    let exe_shown = crate::paths::scrub(&g.exe.display().to_string());
    let runtime = if g.native { "Native Linux" } else { "Windows (Proton/Wine)" };
    let source = if g.source.is_empty() { "Manual" } else { g.source.as_str() };
    let meta_short = format!("{source}  ·  {runtime}");
    // The banner shows the short line; the full one lives in the Game & Prefix footer.
    let meta = format!("{meta_short}  ·  {exe_shown}");
    let hero = match app.hero.get(&g.id) {
        Some(crate::app::ArtState::Ready(tex)) => Some(tex.clone()),
        _ => None,
    };
    if let Some(tex) = hero {
        let avail = ui.available_width();
        // Edge to edge, but kept modest on purpose: a 400px banner used to eat half the
        // window and left the option area below the tabs only a few cards tall.
        let h = (avail * 0.22).clamp(170.0, 250.0);
        let (band, _) = ui.allocate_exact_size(egui::vec2(avail, h), Sense::hover());
        // The banner extends into the panel padding to sit flush with the top bar,
        // but never under a notice banner: that overlapped it.
        let top = if app.notice.is_some() { band.top() } else { band.top() - PAD_Y as f32 };
        let rect = egui::Rect::from_min_max(
            egui::pos2(band.left() - PAD_X as f32, top),
            egui::pos2(band.right() + PAD_X as f32, band.bottom()),
        );
        let img = tex.size_vec2();
        // Cover-fit: crop the overflowing side instead of stretching the artwork.
        // The window anchors to the TOP of the image: game artwork puts its title
        // in the upper third, and a centred crop was chopping it off (Rocket League).
        let scale = (rect.width() / img.x).max(rect.height() / img.y);
        let crop_h = (rect.height() / (img.y * scale)).min(1.0);
        let uv = egui::Rect::from_center_size(
            egui::pos2(0.5, (crop_h * 0.5).min(0.5)),
            egui::vec2((rect.width() / (img.x * scale)).min(1.0), crop_h),
        );
        let p = ui.painter_at(rect);
        p.image(tex.id(), rect, uv, Color32::WHITE);
        // Soften the very top so the picture meets the bar above it, and sink the foot of the
        // banner into the page colour so there is no hard edge anywhere.
        gradient(
            &p,
            egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.right(), rect.top() + rect.height() * 0.16),
            ),
            true,
            Color32::from_black_alpha(140),
            Color32::TRANSPARENT,
        );
        // Fade only the lower part, so the artwork stays visible and then melts into the page.
        gradient(
            &p,
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - rect.height() * 0.52),
                egui::pos2(rect.center().x, rect.bottom()),
            ),
            true,
            Color32::TRANSPARENT,
            Color32::from_black_alpha(150),
        );
        gradient(
            &p,
            egui::Rect::from_min_max(
                egui::pos2(rect.center().x, rect.bottom() - rect.height() * 0.52),
                rect.right_bottom(),
            ),
            true,
            Color32::TRANSPARENT,
            Color32::from_black_alpha(150),
        );
        gradient(
            &p,
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - rect.height() * 0.34),
                rect.right_bottom(),
            ),
            true,
            Color32::TRANSPARENT,
            theme::BG,
        );
        // Centred over the artwork, the way a store page sets a game's name.
        let max_w = rect.width() * 0.86;
        // Anti-cheat status for the banner corner, when the project tracks this game.
        let db_status = app.anticheat.as_ref().and_then(|db| db.lookup(&g.name));
        let size = (rect.height() * 0.15).clamp(32.0, 46.0);
        let title = fit_text(&p, &g.name, egui::FontId::new(size, theme::semibold()), max_w);
        let meta = fit_text(&p, &meta_short, egui::FontId::proportional(14.0), max_w);
        // One status row in the banner's bottom-right corner, on the same baseline
        // as the meta line at the bottom-left: the ProtonDB rating with its real
        // orbit mark, then the anti-cheat verdict. Two separate rows used to float
        // here and the anti-cheat line drifted left of the rating (it reused the
        // running edge that belongs to a single row), which looked broken.
        let row = rect.bottom() - 22.0;
        let status_font = egui::FontId::proportional(13.0);
        let mut right = rect.right() - 24.0;
        let mut has_status = false;
        if let Some(st) = db_status {
            let line = format!("Anti-cheat: {}", st.label());
            let w = p
                .layout_no_wrap(line.clone(), status_font.clone(), st.color())
                .size()
                .x;
            p.text(
                egui::pos2(right - w, row),
                egui::Align2::LEFT_BOTTOM,
                line,
                status_font.clone(),
                st.color(),
            );
            // Anti-cheat only exists for online modes, so spell out what the
            // verdict actually means instead of leaving a bare "Supported".
            let hit = egui::Rect::from_min_size(
                egui::pos2(right - w, row - 15.0),
                egui::vec2(w, 15.0),
            );
            ui.interact(
                hit,
                egui::Id::unique(("banner-anticheat", g.id.as_str())),
                Sense::hover(),
            )
                .on_hover_text(
                    "AreWeAntiCheatYet: this game's anti-cheat runs on Linux, so its online \
                     modes should work. Games with no anti-cheat have no entry here.",
                );
            right -= w;
            has_status = true;
        }
        if !g.native {
            if let Some(sum) = g.steam_appid.and_then(|a| app.protondb.get(&a)).cloned() {
                if has_status {
                    let sep = "  ·  ";
                    let w = p
                        .layout_no_wrap(sep.to_string(), status_font.clone(), theme::MUTED)
                        .size()
                        .x;
                    p.text(
                        egui::pos2(right - w, row),
                        egui::Align2::LEFT_BOTTOM,
                        sep,
                        status_font.clone(),
                        theme::MUTED,
                    );
                    right -= w;
                }
                let mut line = format!("ProtonDB {}", sum.tier_label());
                if sum.total > 0 {
                    line.push_str(&format!("  ·  {} reports", sum.total));
                }
                let colour = sum.tier_color();
                let w = p
                    .layout_no_wrap(line.clone(), status_font.clone(), colour)
                    .size()
                    .x;
                p.text(
                    egui::pos2(right - w, row),
                    egui::Align2::LEFT_BOTTOM,
                    line,
                    status_font.clone(),
                    colour,
                );
                right -= w;
                if let Some(logo) = app.brand_texture(ui.ctx(), "ProtonDB") {
                    let logo_size = logo.size_vec2();
                    let s = (13.0f32 / logo_size.x.max(logo_size.y)).min(1.0);
                    let lrect = egui::Rect::from_center_size(
                        egui::pos2(right - 7.0, row - 6.0),
                        logo_size * s,
                    );
                    p.image(
                        logo.id(),
                        lrect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                        colour,
                    );
                }
            }
        }
        // Draw Steam's transparent title logo at bottom-left when we have one; it
        // is the same wordmark Steam uses to overlay its library hero, so it never
        // collides with the game's own central character art. Without a logo, fall
        // back to left-aligned text (still never centered over the character).
        let logo_ready = match app.logos.get(&g.id) {
            Some(crate::app::ArtState::Ready(tex)) => Some(tex.clone()),
            _ => None,
        };
        let pad_x = 24.0;
        let pad_y = 20.0;
        if let Some(tex) = logo_ready {
            let src = tex.size_vec2();
            let max_w = rect.width() * 0.42;
            let max_h = rect.height() * 0.48;
            let scale = (max_w / src.x).min(max_h / src.y).min(1.0);
            let draw = egui::vec2(src.x * scale, src.y * scale);
            let topleft = egui::pos2(rect.left() + pad_x, rect.bottom() - pad_y - draw.y);
            let logo_rect = egui::Rect::from_min_size(topleft, draw);
            let sized = egui::load::SizedTexture::new(tex.id(), draw);
            egui::Image::new(sized).paint_at(ui, logo_rect);
            p.text(
                egui::pos2(rect.left() + pad_x, rect.bottom() - pad_y + 2.0),
                egui::Align2::LEFT_TOP,
                &meta,
                egui::FontId::proportional(13.0),
                theme::MUTED,
            );
        } else {
            p.text(
                egui::pos2(rect.left() + pad_x, rect.bottom() - pad_y - 22.0),
                egui::Align2::LEFT_BOTTOM,
                &title,
                egui::FontId::new(size, theme::semibold()),
                theme::HEAD,
            );
            p.text(
                egui::pos2(rect.left() + pad_x, rect.bottom() - pad_y),
                egui::Align2::LEFT_BOTTOM,
                &meta,
                egui::FontId::proportional(14.0),
                theme::MUTED,
            );
        }
        ui.add_space(8.0);
    } else {
        ui.horizontal(|ui| {
            if let Some(crate::app::ArtState::Ready(tex)) = app.art.get(&g.id) {
                let src = egui::load::SizedTexture::new(tex.id(), egui::vec2(64.0, 96.0));
                ui.add(egui::Image::new(src).corner_radius(egui::CornerRadius::same(6)));
                ui.add_space(12.0);
            }
            ui.vertical(|ui| {
                ui.label(theme::bold(&g.name).size(24.0));
                ui.add_space(2.0);
                ui.label(small(meta));
            });
        });
    }

    ui.add_space(12.0);

    // Primary Action Bar: [ Play ]  [ Internet: Blocked / Allowed ]  [ Auto-tune ]  [ More... ]
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
        let running_this = app.is_running(Some(&g.id));
        if running_this {
            if ui
                .add(primary_large(&with(ic::STOP, "Stop game")))
                .clicked()
            {
                app.stop_running();
            }
        } else if ui
            .add(primary_large(&with(ic::PLAY, "Play")))
            .clicked()
        {
            let ctx = ui.ctx().clone();
            app.play(&g.id, &ctx);
        }

        if ui
            .add(theme::secondary_large(&with(ic::LIGHTNING, "Auto-tune")))
            .on_hover_text("Apply recommended sync, GPU, VRAM guard, and FPS cap settings for your detected hardware.")
            .clicked()
        {
            app.apply_recommended_to(&g.id);
        }

        more_menu(app, ui, &g);
    });

    ui.add_space(16.0);

    // Tabs
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (t, icon, label) in [
            (Tab::Overview, ic::INFO, "Overview"),
            (Tab::Tune, ic::SLIDERS, "Performance & Tuning"),
            (Tab::Launch, ic::SHIELD_CHECK, "Launch & Isolation"),
            (Tab::Log, ic::NOTE, "Log"),
        ] {
            let active = app.tab == t;
            let btn = egui::Button::new(
                RichText::new(with(icon, label))
                    .color(if active { theme::HEAD } else { theme::MUTED }),
            )
            .fill(if active { theme::RAISED } else { Color32::TRANSPARENT })
            .stroke(if active {
                Stroke::new(1.0, theme::LINE)
            } else {
                Stroke::NONE
            })
            .min_size(Vec2::new(0.0, 32.0));
            if ui.add(btn).clicked() {
                app.tab = t;
            }
        }
    });
    ui.separator();
    ui.add_space(8.0);

    let mut area = egui::ScrollArea::vertical().id_salt("detail_tabs");
    // Screenshot aid: jump the detail pane to a known offset so a card further down is captured.
    if let Some(off) = std::env::var("LAUNCHER_SHOT_TABS")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        area = area.vertical_scroll_offset(off);
    }
    area.show(ui, |ui| match app.tab {
        Tab::Overview => overview_tab(app, ui, &g),
        Tab::Tune => tune_tab(app, ui, &g),
        Tab::Launch => launch_tab(app, ui, &g),
        Tab::Log => log_tab(app, ui, &g),
    });
}

fn empty_library(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(40.0);
    card(ui, |ui| {
        ui.label(theme::bold("Add your first game").size(22.0));
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Pick any Windows .exe or native Linux binary. Recommended performance settings are applied automatically for your hardware, and you can block internet on any game in one click.",
                )
                .color(theme::TEXT),
            )
            .wrap(),
        );
        ui.add_space(14.0);
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            if ui
                .add(primary(&with(ic::PLUS, "Add Windows .exe")))
                .clicked()
            {
                app.pick(
                    Target::AddExe,
                    PickKind::File,
                    "Choose Windows game executable (.exe)",
                    Some(("Windows executable", &["exe"])),
                    None,
                    &ctx,
                );
            }
            if ui
                .add(secondary(&with(ic::PLUS, "Add Native Linux")))
                .clicked()
            {
                app.pick(
                    Target::AddNative,
                    PickKind::File,
                    "Choose native Linux executable",
                    None,
                    None,
                    &ctx,
                );
            }
            if ui
                .add(secondary(&with(ic::NOTE, "Enter path manually…")))
                .clicked()
            {
                app.modal = Some(Modal::AddManual {
                    name: String::new(),
                    exe: String::new(),
                    native: false,
                });
            }
        });
    });
}

fn more_menu(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let resp = ui.add(theme::secondary_large(&with(ic::MORE, "More")));
    egui::Popup::menu(&resp).show(|ui| {
        let pin_label = if g.pinned { "Unpin game" } else { "Pin to top" };
        let pin_icon = if g.pinned { ic::PIN_OFF } else { ic::PIN };
        if ui.button(with(pin_icon, pin_label)).clicked() {
            if let Some(gm) = app.lib.get_mut(&g.id) {
                gm.pinned = !gm.pinned;
                app.lib.save();
            }
            ui.close();
        }
        let dir = g.effective_working_dir();
        if dir.is_dir() && ui.button(with(ic::FOLDER, "Open game folder")).clicked() {
            app.open_path(&dir);
            ui.close();
        }
        if !g.native {
            let pfx = g.effective_prefix(&app.s);
            if pfx.is_dir() && ui.button(with(ic::FOLDER, "Open Wine prefix")).clicked() {
                app.open_path(&pfx);
                ui.close();
            }
            if pfx.is_dir() && ui.button(with(ic::STOP, "Kill prefix wineserver")).clicked() {
                if let Ok(r) = crate::ops::pick_runner(&app.runners, g, &app.s) {
                    crate::runner::kill_prefix(r, &pfx);
                    app.notify("Killed Wine prefix processes.", false);
                }
                ui.close();
            }
            if pfx.is_dir() && ui.button(with(ic::REFRESH, "Reset Wine prefix…")).clicked() {
                app.modal = Some(Modal::ResetPrefix(g.id.clone()));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(with(ic::TRASH, "Uninstall…")).clicked() {
            app.modal = Some(Modal::Uninstall(g.id.clone()));
            ui.close();
        }
        if ui.button(with(ic::MINUS, "Remove from library…")).clicked() {
            app.modal = Some(Modal::Remove(g.id.clone()));
            ui.close();
        }
    });
}

fn overview_tab(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let sys = app.system.clone().unwrap_or_default();
    let hz = app.s.effective_hz(&sys);
    let (eff_game, _, _) = app.launch_view(g);
    let cap = crate::tune::effective_fps_cap(&eff_game.perf, hz, app.s.vrr);

    let wide = ui.available_width() >= 740.0;
    if wide {
        let gap = 18.0;
        let col_w = ((ui.available_width() - gap) * 0.5).floor();
        // Top: the two tile-grid cards side by side. The shorter cards (Game & Prefix,
        // hardware profile) span the full width below as footer strips, so no column is
        // left with a large empty gap beside it.
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                game_status_card(app, ui, g, cap);
            });
            ui.add_space(gap);
            ui.vertical(|ui| {
                ui.set_width(col_w);
                your_pc_card(app, ui, &sys);
            });
        });
        ui.add_space(12.0);
        game_details_card(app, ui, g);
        ui.add_space(12.0);
        recommended_card(app, ui, &sys);
    } else {
        game_status_card(app, ui, g, cap);
        ui.add_space(12.0);
        game_details_card(app, ui, g);
        ui.add_space(12.0);
        your_pc_card(app, ui, &sys);
        ui.add_space(12.0);
        recommended_card(app, ui, &sys);
    }
}

fn game_details_card(app: &App, ui: &mut egui::Ui, g: &Game) {
    card(ui, |ui| {
        section_title(ui, "Game & Prefix");
        let source = if g.source.is_empty() {
            "Manual".to_string()
        } else {
            g.source.clone()
        };
        let runner = if g.native {
            "Native Linux".into()
        } else {
            crate::ops::pick_runner(&app.runners, g, &app.s)
                .map(|r| r.name.clone())
                .unwrap_or_else(|_| "None found".into())
        };
        let exe_dir = g
            .effective_working_dir()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unknown".into());
        let pfx = if g.native {
            "Not needed".into()
        } else {
            let p = g.effective_prefix(&app.s);
            if p.is_dir() {
                "Ready".into()
            } else {
                "Created on Play".into()
            }
        };
        let items = [
            ("Source", source),
            ("Runner", runner),
            ("Game folder", exe_dir),
            ("Wine prefix", pfx),
        ];
        // Full-width footer strip: one clean row of four, no side gap.
        let per_row = if ui.available_width() >= 560.0 { 4 } else { 2 };
        tile_grid_n(ui, &items, per_row);
    });
}

fn game_status_card(app: &App, ui: &mut egui::Ui, g: &Game, cap: Option<u32>) {
    card(ui, |ui| {
        section_title(ui, "Status");
        let playtime = if g.total_secs < 60 {
            "Under 1 min".into()
        } else {
            let mins = g.total_secs / 60;
            if mins >= 60 {
                format!("{}h {}m", mins / 60, mins % 60)
            } else {
                format!("{mins}m")
            }
        };
        let last = g
            .last_played
            .map(crate::paths::ago)
            .unwrap_or_else(|| "Never".into());
        let fps = cap
            .map(|c| format!("{c} fps"))
            .unwrap_or_else(|| "Uncapped".into());
        let sync = if g.perf.ntsync && app.system.as_ref().is_some_and(|s| s.ntsync) {
            "ntsync"
        } else if g.perf.esync_fsync {
            "fsync / esync"
        } else {
            "Default"
        };

        // Only what is worth a glance here: the internet state lives in Launch &
        // Isolation, lsfg/OptiScaler/shader details in Performance & Tuning.
        let items = [
            ("Playtime", playtime),
            ("Last played", last),
            ("FPS cap", fps),
            ("Sync", sync.into()),
        ];
        tile_grid(ui, &items);
    });
}

fn recommended_card(app: &mut App, ui: &mut egui::Ui, sys: &crate::system::SystemInfo) {
    card(ui, |ui| {
        section_title(ui, "Auto-detected hardware profile");
        if app.specs_hidden() {
            ui.label(small("Hidden by Streamer mode."));
        } else {
            for line in crate::tune::summary(sys, &app.s) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ic::CHECK).color(theme::MUTED).size(14.0));
                    ui.add(egui::Label::new(RichText::new(line).color(theme::TEXT)).wrap());
                });
            }
        }
    });
}

fn your_pc_card(app: &App, ui: &mut egui::Ui, sys: &crate::system::SystemInfo) {
    card(ui, |ui| {
        section_title(ui, "Your PC");
        let gpu = sys
            .main_gpu()
            .map(|g| crate::system::short_hw_name(&g.name))
            .unwrap_or_else(|| "Unknown".into());
        // The VRAM belongs on the Graphics card tile: as a fifth tile it was left
        // alone on a third row, so this card stood taller than Status and left a
        // dead half-row. NVIDIA's marketing name already carries the size
        // ("RTX 4060 8GB"), so only append the capacity when it does not.
        let gpu_value = match sys.vram_gb() {
            Some(v) => {
                let n = format!("{v:.0}");
                let compact = gpu.to_lowercase().replace(' ', "");
                if compact.contains(&format!("{n}gb")) {
                    gpu
                } else {
                    format!("{gpu} · {n} GB")
                }
            }
            None => gpu,
        };
        let ram = sys
            .ram_gb
            .map(|r| format!("{r:.0} GB"))
            .unwrap_or_else(|| "Unknown".into());
        let cpu = sys
            .cpu
            .as_deref()
            .map(crate::system::short_hw_name)
            .unwrap_or_else(|| "Unknown".into());
        let hz = format!("{} Hz", app.s.effective_hz(sys));

        let (gpu_value, ram, cpu, hz) = if app.specs_hidden() {
            (
                "Hidden".to_string(),
                "Hidden".to_string(),
                "Hidden".to_string(),
                "Hidden".to_string(),
            )
        } else {
            (gpu_value, ram, cpu, hz)
        };
        let items = [
            ("Graphics card", gpu_value),
            ("System RAM", ram),
            ("Processor", cpu),
            ("Display", hz),
        ];
        tile_grid(ui, &items);
    });
}

fn tile_grid(ui: &mut egui::Ui, items: &[(&str, String)]) {
    tile_grid_n(ui, items, 2);
}

fn tile_grid_n(ui: &mut egui::Ui, items: &[(&str, String)], per_row: usize) {
    let per_row = per_row.max(1);
    let rows: Vec<_> = items.chunks(per_row).collect();
    for (ri, r) in rows.iter().enumerate() {
        ui.columns(per_row, |cols| {
            for (j, (col, (label, val))) in cols.iter_mut().zip(r.iter()).enumerate() {
                let resp = col
                    .vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(theme::bold(val.as_str()).size(15.5)).truncate());
                        ui.add(egui::Label::new(small(*label)).truncate());
                    })
                    .response;
                if j > 0 {
                    let x = resp.rect.left() - col.spacing().item_spacing.x / 2.0 - 4.0;
                    col.painter()
                        .vline(x, resp.rect.y_range(), Stroke::new(1.0, theme::CARD_LINE));
                }
            }
        });
        ui.add_space(5.0);
        if ri + 1 < rows.len() {
            let y = ui.cursor().min.y;
            ui.painter()
                .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme::CARD_LINE));
            ui.add_space(6.0);
        }
    }
}

/// Tune-tab labels are the settings people actually read, and the default body size read too
/// small next to the buttons (the same complaint as the runner list), so each card body steps
/// up to a semibold 16 for the duration of the card.
fn readable_body(ui: &mut egui::Ui) {
    ui.style_mut().text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(17.5, crate::theme::semibold()),
    );
}

fn tune_tab(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let sys = app.system.clone().unwrap_or_default();
    let mut perf = g.perf.clone();
    let mut changed = false;
    // What the launch will really do: a 32-bit game cannot load the 64-bit lsfg-vk layer
    // or a 64-bit-only MangoHud, so those cards say so instead of promising it.
    let (_, eff_sys, _) = app.launch_view(g);
    let is32 = app.exe32.get(&g.exe).copied().unwrap_or(false);
    let mangohud_hooks = eff_sys.has_mangohud;

    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "Hardware-aware tuning");
        ui.add(
            egui::Label::new(small(
                "The best sync, GPU driver flags, low-VRAM protection, and FPS cap for \
                 your machine. Apply them with the Auto-tune button above.",
            ))
            .wrap(),
        );
    });

    ui.add_space(10.0);

    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "Sync & System");
        changed |= ui
            .checkbox(
                &mut perf.ntsync,
                if sys.ntsync {
                    "Proton ntsync (/dev/ntsync detected)"
                } else {
                    "Proton ntsync (/dev/ntsync not present on this kernel)"
                },
            )
            .changed();
        changed |= ui
            .checkbox(&mut perf.esync_fsync, "fsync / esync fallback")
            .changed();
        changed |= ui
            .checkbox(&mut perf.shader_cache, "Persistent 12 GB shader disk cache")
            .changed();
        ui.add_enabled_ui(sys.has_gamemode, |ui| {
            changed |= ui
                .checkbox(&mut perf.gamemode, "Feral GameMode (CPU governor + I/O priority)")
                .on_disabled_hover_text("gamemoderun not found in PATH")
                .changed();
        });
        if !sys.has_gamemode {
            missing_dep(app, ui, crate::deps::Dep::GameMode);
        }
    });

    ui.add_space(10.0);

    // Show FPS gets its own card: it is the setting people look for by name.
    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "Show FPS");
        // The counter CAN be drawn for this game? Native 32-bit games get nothing:
        // MangoHud cannot hook them, and there is no DXVK to fall back to.
        let counter_possible = sys.has_mangohud && (mangohud_hooks || !g.native);
        if !counter_possible && perf.mangohud {
            // No counter can be drawn for this game, so the tick is cleared rather
            // than left as a dead checkmark the user can never untick.
            perf.mangohud = false;
            changed = true;
        }
        ui.add_enabled_ui(counter_possible, |ui| {
            changed |= ui
                .checkbox(&mut perf.mangohud, "Show an FPS counter while playing")
                .on_disabled_hover_text(if sys.has_mangohud {
                    "MangoHud cannot hook this 32-bit game"
                } else {
                    "mangohud not found in PATH"
                })
                .changed();
        });
        if perf.mangohud && sys.has_mangohud {
            ui.add_space(8.0);
            ui.add_enabled_ui(mangohud_hooks, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Position");
                    let mut corner = app.s.fps_position;
                    egui::ComboBox::from_id_salt("fps_corner")
                        .width(150.0)
                        .selected_text(corner.label())
                        .show_ui(ui, |ui| {
                            for c in crate::settings::FpsCorner::ALL {
                                ui.selectable_value(&mut corner, c, c.label());
                            }
                        });
                    if corner != app.s.fps_position {
                        app.s.fps_position = corner;
                        app.s.save();
                    }
                });
            });
            if !mangohud_hooks && !g.native {
                ui.label(small(
                    "DXVK's counter is always top-left, so the position does not apply.",
                ));
            }
        }
        ui.add_space(4.0);
        if sys.has_mangohud && !mangohud_hooks {
            ui.add(egui::Label::new(small(if g.native {
                "This is a 32-bit game and MangoHud has no 32-bit library on this system, \
                 so no counter can be drawn."
            } else {
                "This is a 32-bit game and MangoHud has no 32-bit library on this system, so \
                 DXVK's own counter is shown instead (top-left, Direct3D 9-11 games only)."
            })).wrap());
            missing_dep(app, ui, crate::deps::Dep::MangoHud32);
        } else if sys.has_mangohud {
            ui.add(egui::Label::new(small(
                "One frame rate, no other statistics, in the corner you pick. MangoHud draws \
                 it over the game, so it works with Proton on both Wayland and X11.",
            )).wrap());
        } else {
            missing_dep(app, ui, crate::deps::Dep::MangoHud);
        }
    });

    ui.add_space(10.0);

    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "GPU & VRAM");
        changed |= ui
            .checkbox(&mut perf.nvapi, "NVIDIA NVAPI + DLSS (PROTON_ENABLE_NVAPI=1)")
            .changed();
        changed |= ui
            .checkbox(&mut perf.radv_gpl, "AMD RADV GPL pipeline library")
            .changed();
        changed |= ui
            .checkbox(
                &mut perf.low_vram_guard,
                "Low-VRAM guard (<= 8 GB VRAM: caps DXVK heap & disables VKD3D HVV)",
            )
            .changed();
    });

    ui.add_space(10.0);

    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "Smart FPS Cap");
        let hz = app.s.effective_hz(&sys);
        let mut eff_perf = perf.clone();
        // The stored tick can still say on for a game that cannot take the layer.
        if is32 || g.native {
            eff_perf.lsfg.on = false;
        }
        let eff = crate::tune::effective_fps_cap(&eff_perf, hz, app.s.vrr);
        let cap_text = eff
            .map(|c| format!("{c} fps"))
            .unwrap_or_else(|| "Uncapped".into());
        let hz_text = if app.specs_hidden() {
            "hidden".to_string()
        } else {
            format!("{hz} Hz")
        };
        ui.label(small(format!(
            "Display: {hz_text} ({}) · Effective limit: {cap_text}",
            if app.s.vrr { "VRR" } else { "fixed" }
        )));
        ui.add_space(4.0);
        changed |= ui
            .checkbox(
                &mut perf.smart_fps_cap,
                "Smart FPS cap (automatically halves/divides refresh rate when lsfg-vk is active)",
            )
            .changed();
        let mut manual = perf.fps_cap > 0;
        if ui.checkbox(&mut manual, "Manual FPS cap override").changed() {
            perf.fps_cap = if manual { hz } else { 0 };
            changed = true;
        }
        if perf.fps_cap > 0 {
            changed |= ui
                .add(egui::Slider::new(&mut perf.fps_cap, 24..=360).suffix(" fps"))
                .changed();
        }
        // Without MangoHud only DXVK can cap, which leaves native, OpenGL, Vulkan and
        // Direct3D 12 games uncapped.
        if eff.is_some() && !sys.has_mangohud {
            ui.add_space(4.0);
            ui.label(small(
                "Without MangoHud the cap only reaches Direct3D 9-11 games through DXVK.",
            ));
            missing_dep(app, ui, crate::deps::Dep::MangoHud);
        } else if eff.is_some() && !mangohud_hooks {
            ui.add_space(4.0);
            ui.label(small(
                "32-bit game: the cap goes through DXVK, so it reaches Direct3D 9-11 only.",
            ));
        }
    });

    ui.add_space(10.0);

    card(ui, |ui| {
        readable_body(ui);
        section_title(ui, "lsfg-vk Frame Generation (Lossless Scaling)");
        // Whether this game can take the layer at all: it injects into the Windows
        // presentation path that Proton/DXVK provide, so native Linux games are out,
        // and a 32-bit game needs the layer's 32-bit build (lsfg-vk 2.0 multilib).
        let lsfg_supported = !g.native && !is32;
        if !lsfg_supported && perf.lsfg.on {
            perf.lsfg.on = false;
            changed = true;
        }
        ui.add_enabled_ui(lsfg_supported, |ui| {
            changed |= ui
                .checkbox(
                    &mut perf.lsfg.on,
                    "Enable lsfg-vk frame generation for this game",
                )
                .changed();
        });
        if !lsfg_supported {
            ui.label(small("lsfg-vk is not supported for this game."));
            if g.native {
                ui.label(small(
                    "Frame generation hooks the Windows presentation path (Proton / DXVK), \
                     which a native Linux game does not use.",
                ));
            } else {
                ui.add(egui::Label::new(small(
                    "This is a 32-bit game; frame generation only works in 64-bit games.",
                )).wrap());
            }
        }
        if perf.lsfg.on {
            row(ui, "Multiplier", "2x doubles framerate; 3x+ for high-Hz panels.", |ui| {
                egui::ComboBox::from_id_salt("lsfg_mult")
                    .selected_text(format!("{}x", perf.lsfg.multiplier))
                    .show_ui(ui, |ui| {
                        for m in [2u32, 3, 4, 5, 6] {
                            changed |= ui
                                .selectable_value(&mut perf.lsfg.multiplier, m, format!("{m}x"))
                                .changed();
                        }
                    });
            });
            row(ui, "Flow scale", "Lower uses less VRAM and GPU time (0.65 recommended <= 8 GB VRAM).", |ui| {
                changed |= ui
                    .add(egui::Slider::new(&mut perf.lsfg.flow_scale, 0.25..=1.0).step_by(0.05))
                    .changed();
            });
            changed |= ui
                .checkbox(&mut perf.lsfg.performance, "Performance mode")
                .changed();
            changed |= ui.checkbox(&mut perf.lsfg.hdr, "HDR mode").changed();
            if !app.lsfg_present || !app.lsfg_dll_present {
                ui.label(small(
                    "Note: lsfg-vk layer or Lossless.dll not currently detected. Check Settings > Runner & Tools.",
                ));
            }
        }
    });

    if !g.native {
        ui.add_space(10.0);
        card(ui, |ui| {
        readable_body(ui);
            section_title(ui, "OptiScaler Upscaler Injector");
            changed |= ui
                .checkbox(
                    &mut perf.optiscaler,
                    "Deploy OptiScaler proxy DLL into game folder on launch",
                )
                .changed();
            if perf.optiscaler {
                row(ui, "Proxy DLL name", "dxgi.dll works for most DX12 games; use version.dll or winmm.dll if blocked.", |ui| {
                    egui::ComboBox::from_id_salt("opti_proxy")
                        .selected_text(perf.optiscaler_proxy.filename())
                        .show_ui(ui, |ui| {
                            for p in ProxyDll::ALL {
                                changed |= ui
                                    .selectable_value(&mut perf.optiscaler_proxy, p, p.filename())
                                    .changed();
                            }
                        });
                });
                ui.label(small(
                    "Original DLLs are backed up automatically and restored when OptiScaler is turned off.",
                ));
                if crate::optiscaler::find_source(&app.s.optiscaler_path).is_none() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(small(
                            "OptiScaler is not downloaded yet, so nothing is deployed when the game starts.",
                        ))
                        .wrap(),
                    );
                    optiscaler_download(app, ui);
                }
                ui.add(
                    egui::Label::new(small(
                        "Single-player only: anti-cheat in online games can ban accounts for injected DLLs.",
                    ))
                    .wrap(),
                );
            }
        });
    }

    if changed {
        if let Some(gm) = app.lib.get_mut(&g.id) {
            gm.perf = perf;
            app.lib.save();
        }
    }
}

fn launch_tab(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let mut updated = g.clone();
    let mut changed = false;

    card(ui, |ui| {
        section_title(ui, "Network isolation (Quick Internet Kill Switch)");
        ui.add_space(6.0);
        let (state_icon, state_text) = if g.offline {
            (ic::WIFI_SLASH, "Internet: Blocked")
        } else {
            (ic::WIFI_HIGH, "Internet: Allowed")
        };
        ui.horizontal(|ui| {
            // The toggle lives here now, where the explanation is.
            if ui
                .add(if g.offline {
                    theme::active_pill_large(&with(state_icon, state_text))
                } else {
                    theme::secondary_large(&with(state_icon, state_text))
                })
                .on_hover_text(if g.offline {
                    "Click to allow internet for this game."
                } else {
                    "Click to block all internet access for this game without touching your system firewall."
                })
                .clicked()
            {
                app.toggle_offline(&g.id);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(b) = app.system.as_ref().and_then(|s| s.net_backend) {
                    ui.label(small(format!("Isolation backend: {}", b.label())));
                }
            });
        });
        if app.system.as_ref().is_some_and(|s| s.net_backend.is_none()) {
            missing_dep(app, ui, crate::deps::Dep::Bubblewrap);
        }
        ui.label(small(
            "Runs the game in a rootless Linux network namespace: no external network \
             interfaces, localhost (127.0.0.1) stays up for local Wine/Steam IPC, and \
             nothing on your system firewall is modified.",
        ));
    });

    ui.add_space(10.0);

    // How this title starts: its own executable, never through the Steam client.
    let steamworks = app.uses_steamworks(g);
    if g.steam_appid.is_some() || steamworks {
        card(ui, |ui| {
            section_title(ui, "Steam");
            ui.label(theme::bold(&with(ic::PLAY, "Started directly, without Steam")).size(15.0));
            ui.label(small(if g.native {
                "Play runs this game's own Linux binary. The Steam client is never launched and \
                 does not need to be running."
            } else {
                "Play runs this game's own executable under Proton. The Steam client is never \
                 launched and does not need to be running."
            }));
            ui.add_space(4.0);
            if steamworks {
                ui.label(small(
                    "This install ships Steamworks, so the game may still ask for a running \
                     Steam client: achievements, cloud saves and the overlay come from it.",
                ));
            } else {
                ui.label(small(
                    "No Steamworks libraries were found in this install, so nothing else is \
                     needed to start it.",
                ));
            }
            if let Some(appid) = g.steam_appid {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(small(
                    "Let the Steam client download, update or verify this game. It opens Steam \
                     and uses the copy you already own, no extra login.",
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(theme::secondary(&with(ic::DOWNLOAD, "Install / update")))
                        .on_hover_text("Opens Steam to download or resume this game.")
                        .clicked()
                    {
                        app.steam_action("install", appid, "Opening Steam to install or update…");
                    }
                    if ui
                        .add(theme::secondary(&with(ic::CHECK_CIRCLE, "Verify files")))
                        .on_hover_text("Asks Steam to check the installed files and repair any that are missing or corrupt.")
                        .clicked()
                    {
                        app.steam_action("validate", appid, "Opening Steam to verify files…");
                    }
                    if ui
                        .add(theme::secondary(&with(ic::TRASH, "Uninstall")))
                        .on_hover_text("Opens Steam's uninstall dialog for this game.")
                        .clicked()
                    {
                        app.steam_action("uninstall", appid, "Opening Steam to uninstall…");
                    }
                });
            }
        });
        ui.add_space(10.0);
    }

    if !g.native {
        card(ui, |ui| {
            section_title(ui, "Runner & Wine Prefix");
            let current_runner = updated
                .runner
                .as_ref()
                .and_then(|id| app.runners.iter().find(|r| &r.id == id).map(|r| r.name.clone()))
                .unwrap_or_else(|| "Global default".into());
            row(ui, "Proton / Wine", "Override the default runner for this game.", |ui| {
                egui::ComboBox::from_id_salt("game_runner")
                    .selected_text(current_runner)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        changed |= ui
                            .selectable_value(&mut updated.runner, None, "Global default")
                            .changed();
                        for r in &app.runners {
                            changed |= ui
                                .selectable_value(
                                    &mut updated.runner,
                                    Some(r.id.clone()),
                                    r.name.clone(),
                                )
                                .changed();
                        }
                    });
            });

            let pfx = updated.effective_prefix(&app.s);
            ui.label("Wine prefix path");
            ui.label(small(crate::paths::scrub(&pfx.display().to_string())));
            let ctx = ui.ctx().clone();
            ui.horizontal(|ui| {
                if ui.add(secondary(&with(ic::FOLDER, "Choose custom prefix…"))).clicked() {
                    app.pick(
                        Target::GamePrefix(g.id.clone()),
                        PickKind::Folder,
                        "Choose Wine prefix folder",
                        None,
                        Some(pfx.display().to_string()),
                        &ctx,
                    );
                }
                if updated.prefix.is_some() && ui.add(secondary("Use default prefix")).clicked() {
                    updated.prefix = None;
                    changed = true;
                }
            });
        });
        ui.add_space(10.0);
    }

    card(ui, |ui| {
        section_title(ui, "Launch arguments & environment");
        ui.label("Launch arguments");
        changed |= ui
            .add(
                egui::TextEdit::singleline(&mut updated.args)
                    .hint_text("e.g. -dx12 -skipintromovies")
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            )
            .changed();
        ui.add_space(6.0);
        ui.label("Environment variables (one KEY=VALUE per line)");
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut updated.env_lines)
                    .desired_rows(4)
                    .hint_text("MANGOHUD=1\nWINEDLLOVERRIDES=dinput8=n,b")
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            )
            .changed();
    });

    if changed {
        if let Some(gm) = app.lib.get_mut(&g.id) {
            *gm = updated;
            app.lib.save();
        }
    }
}

fn log_tab(app: &mut App, ui: &mut egui::Ui, g: &Game) {
    let mut lines: Vec<String> = if let Some((jid, j)) = &app.job {
        if jid == &g.id {
            j.lock().unwrap().log.clone()
        } else {
            read_saved_log(&g.id)
        }
    } else {
        read_saved_log(&g.id)
    };
    // Live lines have not been through the log writer's scrubbing yet.
    if app.s.streamer_mode {
        lines = lines.iter().map(|l| crate::paths::scrub(l)).collect();
    }

    card(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "Process log");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ctx = ui.ctx().clone();
                if ui.add(secondary(&with(ic::EXPORT, "Export…"))).clicked() {
                    app.pick(
                        Target::ExportLog(g.id.clone()),
                        PickKind::Save,
                        "Save session log",
                        Some(("Log", &["log", "txt"])),
                        Some(format!("{}.log", g.id)),
                        &ctx,
                    );
                }
                if ui.add(secondary(&with(ic::COPY, "Copy"))).clicked() {
                    ctx.copy_text(lines.join("\n"));
                    app.notify("Copied log to clipboard.", false);
                }
            });
        });
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(theme::WELL)
            .stroke(Stroke::new(1.0, theme::CARD_LINE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(380.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if lines.is_empty() {
                            ui.label(small("No run log yet. Press Play to capture output."));
                        } else {
                            let text = lines.join("\n");
                            ui.add(
                                egui::Label::new(RichText::new(text).monospace().small().color(theme::TEXT))
                                    .wrap(),
                            );
                        }
                    });
            });
    });
}

fn read_saved_log(id: &str) -> Vec<String> {
    let path = crate::paths::logs_dir().join(format!("{id}.log"));
    std::fs::read_to_string(path)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}


/// Runs whatever the Epic page queued up this frame, once the widgets are done borrowing `app`.
fn apply_epic_actions(
    app: &mut App,
    ctx: &egui::Context,
    ask: Option<String>,
    check: Option<String>,
    update: Option<String>,
    play: Option<String>,
    add: Option<String>,
    move_ask: Option<String>,
    stop: bool,
) {
    if stop {
        app.stop_running();
    }
    if let Some(name) = ask {
        app.epic_ask_install(&name);
    }
    if let Some(name) = check {
        app.epic_check_updates(&name, ctx);
    }
    if let Some(name) = update {
        // An available update is queued first; pressing it again (now labelled "Start update")
        // begins the download. Auto-start in Settings skips the wait.
        if app
            .lib
            .queue
            .iter()
            .any(|q| q.store == "Epic Games" && q.app_name == name)
        {
            app.start_queued(&name, ctx);
        } else {
            app.enqueue_update(&name, ctx);
        }
    }
    if let Some(id) = play {
        app.play(&id, ctx);
    }
    if let Some(name) = add {
        app.add_epic_game(&name, true);
    }
    if let Some(name) = move_ask {
        app.epic_ask_move(&name);
    }
}

/// The update control for an installed Epic game. "Check for updates" runs the FAST remote
/// version check (never reads local files). When a newer build exists it queues the update and
/// the control becomes "Start update"; nothing downloads until the user asks (or auto-start is on).
fn epic_update_button(
    ui: &mut egui::Ui,
    app: &App,
    app_name: &str,
    check: &mut Option<String>,
    update: &mut Option<String>,
) {
    if app.epic_checking.as_deref() == Some(app_name) {
        ui.add_enabled(false, secondary(&with(ic::REFRESH, "Checking…")));
    } else if let Some(latest) = app.epic_update_avail.get(app_name) {
        let queued = app
            .lib
            .queue
            .iter()
            .any(|q| q.store == "Epic Games" && q.app_name == app_name);
        let (label, tip) = if queued {
            (
                with(ic::PLAY, "Start update"),
                format!("Waiting in Downloads (latest: {latest}). Starts it now."),
            )
        } else {
            (
                with(ic::DOWNLOAD, "Queue update"),
                format!("Adds the newer build (latest: {latest}) to Downloads. Nothing starts until you press Start."),
            )
        };
        if ui.add(primary(&label)).on_hover_text(tip).clicked() {
            *update = Some(app_name.to_string());
        }
    } else if ui
        .add(secondary(&with(ic::REFRESH, "Check for updates")))
        .on_hover_text("Asks Epic whether a newer build exists. It reads no game files, so it is quick.")
        .clicked()
    {
        *check = Some(app_name.to_string());
    }
}

/// Wide artwork for a game page: the same banner the library detail uses, sized to the column.
fn wide_art(ui: &mut egui::Ui, app: &App, art_id: &str, title: &str, w: f32) {
    // The slot adapts to the artwork's own aspect so the picture is never cropped and
    // never gets black bars: slot aspect == image aspect makes cover and contain agree.
    let tex = match app.hero.get(art_id) {
        Some(crate::app::ArtState::Ready(tex)) => Some(tex),
        _ => match app.art.get(art_id) {
            Some(crate::app::ArtState::Ready(tex)) => Some(tex),
            _ => None,
        },
    };
    let img = tex.map(|t| t.size_vec2());
    // The card's actions (Install, Play, Move) sit under the artwork, so the slot is
    // capped: a tall portrait cover used to push them below the window's bottom edge.
    let h = match img {
        Some(img) => (w * img.y / img.x).clamp(140.0, 300.0),
        None => (w * 0.5).clamp(140.0, 220.0),
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, egui::CornerRadius::same(8), theme::WELL);
    match (tex, img) {
        (Some(tex), Some(img)) => {
            // Backdrop: the same art covering the whole slot, dimmed to the panel tone,
            // so any rounding overshoot or off-by-one pixel is never a flat slab.
            let bg_scale = (rect.width() / img.x).max(rect.height() / img.y);
            let bg_uv = egui::Rect::from_center_size(
                egui::pos2(0.5, 0.5),
                egui::vec2(
                    (rect.width() / (img.x * bg_scale)).min(1.0),
                    (rect.height() / (img.y * bg_scale)).min(1.0),
                ),
            );
            p.add(egui::Shape::image(
                tex.id(),
                rect,
                bg_uv,
                Color32::from_black_alpha(160),
            ));
            // Foreground: the whole artwork, scaled to fit inside the slot, never cropped.
            let fit_scale = (rect.width() / img.x).min(rect.height() / img.y);
            let size = egui::vec2(img.x * fit_scale, img.y * fit_scale);
            let fit = egui::Rect::from_center_size(rect.center(), size);
            p.add(egui::Shape::image(
                tex.id(),
                fit,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            ));
        }
        _ => {
            let letter = title
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_ascii_uppercase().to_string())
                .unwrap_or_default();
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                letter,
                egui::FontId::new(56.0, theme::semibold()),
                theme::FAINT,
            );
        }
    }
}

/// One label/value line, the way a store lists a game's facts.
/// Which platform badge an info row shows: the penguin for native Linux, the flag for Windows.
#[derive(PartialEq)]
enum MarkKind {
    Tux,
    Win,
}

fn info_row(
    app: &mut App,
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    value: String,
    mark: Option<MarkKind>,
    brand: Option<egui::TextureHandle>,
) {
    ui.horizontal(|ui| {
        if let Some(tex) = brand {
            // The store's real mark replaces the glyph, aspect-fit in a small slot.
            let (slot, _) = ui.allocate_exact_size(egui::vec2(17.0, 15.0), egui::Sense::hover());
            let size = tex.size_vec2();
            let s = (slot.width() / size.x).min(slot.height() / size.y);
            ui.painter().image(
                tex.id(),
                egui::Rect::from_center_size(slot.center(), size * s),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                theme::MUTED,
            );
            ui.label(
                egui::RichText::new(label.to_string())
                    .size(13.5)
                    .color(theme::MUTED),
            );
        } else {
            ui.label(
                egui::RichText::new(with(icon, label))
                    .size(13.5)
                    .color(theme::MUTED),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value)
                    .family(theme::semibold())
                    .size(13.5)
                    .color(theme::HEAD),
            );
            if let Some(kind) = mark {
                // Right-to-left layout, so this lands immediately left of the value.
                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 15.0), egui::Sense::hover());
                let rect = egui::Rect::from_center_size(
                    r.center(),
                    egui::vec2(
                        match kind {
                            MarkKind::Tux => 11.0,
                            MarkKind::Win => 12.0,
                        },
                        14.0,
                    ),
                );
                match kind {
                    MarkKind::Tux => {
                        ic::paint_tux(&ui.painter_at(r), rect, theme::MUTED, theme::BG)
                    }
                    MarkKind::Win => {
                        let win = app.win_texture(ui.ctx());
                        ui.painter_at(r).image(
                            win.id(),
                            rect,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                            theme::MUTED,
                        );
                    }
                }
                ui.add_space(2.0);
            }
        });
    });
}

/// The left side of a compatibility row on the Stores game page: the real
/// ProtonDB orbit mark for that row, a glyph for the others.
fn compat_label(app: &mut App, ui: &mut egui::Ui, label: &str) {
    if label == "ProtonDB" {
        if let Some(tex) = app.brand_texture(ui.ctx(), "ProtonDB") {
            let (slot, _) = ui.allocate_exact_size(egui::vec2(17.0, 15.0), egui::Sense::hover());
            let size = tex.size_vec2();
            let s = (slot.width() / size.x).min(slot.height() / size.y);
            ui.painter().image(
                tex.id(),
                egui::Rect::from_center_size(slot.center(), size * s),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                theme::MUTED,
            );
            ui.label(
                egui::RichText::new(label.to_string())
                    .size(13.5)
                    .color(theme::MUTED),
            );
            return;
        }
    }
    let icon = if label == "Anti-cheat" {
        ic::SHIELD_CHECK
    } else {
        ic::INFO
    };
    ui.label(
        egui::RichText::new(with(icon, label))
            .size(13.5)
            .color(theme::MUTED),
    );
}

/// A game's own page inside Stores: artwork, what Epic knows about it, and the one action that
/// applies right now. Clicking a tile opens this; Back returns to the shelf.
fn epic_game_page(app: &mut App, ui: &mut egui::Ui, g: &crate::epic::EpicGame) {
    let ctx = ui.ctx().clone();
    let art_id = format!("epic:{}", g.app_name);
    // Artwork is cached per library id when the game is already imported, so reuse that file
    // instead of downloading the same picture a second time under the store key.
    let art_key = app
        .lib
        .games
        .iter()
        .find(|x| x.source_key == art_id)
        .map(|x| x.id.clone())
        .unwrap_or_else(|| art_id.clone());
    app.ensure_cover(&art_key, &g.title, None, &art_id, &ctx);
    app.ensure_hero(&art_key, &ctx);
    app.epic_load_info(&g.app_name, &ctx);

    // Backdrop: the wide art, dimmed, breaking out of the page padding so it reads like a store.
    let mut bg = ui.max_rect();
    bg.min.x -= PAD_X as f32;
    bg.max.x += PAD_X as f32;
    bg.min.y -= PAD_Y as f32;
    let backdrop = app
        .hero
        .get(&art_key)
        .or_else(|| app.art.get(&art_key));
    if let Some(crate::app::ArtState::Ready(tex)) = backdrop {
        let img = tex.size_vec2();
        let scale = (bg.width() / img.x).max(bg.height() / img.y);
        let uv = egui::Rect::from_center_size(
            egui::pos2(0.5, 0.5),
            egui::vec2(
                (bg.width() / (img.x * scale)).min(1.0),
                (bg.height() / (img.y * scale)).min(1.0),
            ),
        );
        ui.painter()
            .add(egui::Shape::image(tex.id(), bg, uv, Color32::from_gray(110)));
        gradient(
            ui.painter(),
            bg,
            true,
            Color32::from_black_alpha(60),
            Color32::from_black_alpha(196),
        );
    }

    let installed = app
        .epic_installed
        .iter()
        .find(|i| i.app_name == g.app_name)
        .cloned();
    let info = app.epic_info.get(&g.app_name).cloned();
    let lib_id = app
        .lib
        .games
        .iter()
        .find(|x| x.source_key == art_id)
        .map(|x| x.id.clone());
    let lib_game = lib_id.as_ref().and_then(|id| app.lib.get(id)).cloned();
    // Compatibility answers for the info card: ProtonDB rates the game's Steam
    // twin (the library entry carries the app id when imported; the UMU database
    // resolves the rest), and the anti-cheat project tracks titles by name.
    app.ensure_anticheat(&ctx);
    let known_appid = lib_game
        .as_ref()
        .and_then(|x| x.steam_appid)
        .or_else(|| {
            crate::umu_db::lookup(&g.title, "egs").and_then(|id| {
                id.strip_prefix("umu-").and_then(|a| a.parse::<u64>().ok())
            })
        });
    // An Epic title the library never imported from Steam has no local app id
    // (Brotato is in no UMU entry), so the row used to spin forever without a
    // request ever being sent. Resolve the Steam twin by title once instead.
    if known_appid.is_none() && !app.appid_cache.contains_key(&g.app_name) {
        app.ensure_protondb_for_title(&g.app_name, &g.title, &ctx);
    }
    let appid_pending = app.appid_pending.contains(&g.app_name);
    let steam_appid = known_appid.or_else(|| app.appid_cache.get(&g.app_name).copied().flatten());
    if let Some(appid) = steam_appid {
        app.ensure_protondb(appid, &ctx);
    }
    // Spin only while an answer is actually on its way; a finished "no rating"
    // or a failed fetch says so instead of pretending to load.
    let protondb_busy =
        appid_pending || steam_appid.is_some_and(|a| app.protondb_pending.contains(&a));
    let protondb_missing = steam_appid.is_some_and(|a| app.protondb_missing.contains(&a));
    let ac_status = app.anticheat.as_ref().and_then(|db| db.lookup(&g.title));
    let busy = app
        .job
        .as_ref()
        .is_some_and(|(id, j)| *id == art_id && j.lock().unwrap().running);
    let running = app
        .job
        .as_ref()
        .is_some_and(|(_, j)| j.lock().unwrap().running);

    let mut back = false;
    let mut ask: Option<String> = None;
    let mut check: Option<String> = None;
    let mut update: Option<String> = None;
    let mut play: Option<String> = None;
    let mut add: Option<String> = None;
    let mut move_ask: Option<String> = None;
    let mut stop = false;

    ui.horizontal(|ui| {
        if ui
            .add(secondary(&with(ic::UNDO, "Back")))
            .on_hover_text("Back to the shelf")
            .clicked()
        {
            back = true;
        }
        ui.label(small(if g.developer.is_empty() {
            "Epic Games".to_string()
        } else {
            format!("Epic Games · {}", g.developer)
        }));
    });
    ui.add_space(12.0);

    let mut epic_scroll = egui::ScrollArea::vertical()
        .id_salt("epic_game_page")
        .auto_shrink([false, false]);
    // Screenshot aid: jump the store page to a known offset so lower cards are captured.
    if let Some(off) = std::env::var("LAUNCHER_SHOT_EPIC")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        epic_scroll = epic_scroll.vertical_scroll_offset(off);
    }
    epic_scroll.show(ui, |ui| {
            let gap = 16.0;
            let total = ui.available_width();
            let left_w = ((total - gap) * 0.46).floor().max(300.0);
            let right_w = (total - gap - left_w).max(280.0);
            ui.horizontal_top(|ui| {
                // Left: the game itself.
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        egui::Frame::new()
                            .fill(GLASS)
                            .stroke(Stroke::new(1.0, GLASS_LINE))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(Margin::same(18))
                            .show(ui, |ui| {
                                ui.set_min_width(left_w - 36.0);
                                wide_art(ui, app, &art_key, &g.title, left_w - 36.0);
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    ui.label(theme::bold(&g.title).size(26.0));
                                    // Sits on the title's baseline, at the size of the
                                    // cap height, so it reads as part of the line.
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(18.0, 20.0),
                                        egui::Sense::hover(),
                                    );
                                    let rect = egui::Rect::from_center_size(
                                        r.center(),
                                        egui::vec2(18.0, if g.native { 19.0 } else { 18.0 }),
                                    );
                                    if g.native {
                                        ic::paint_tux(
                                            &ui.painter_at(r),
                                            rect,
                                            theme::MUTED,
                                            theme::BG,
                                        );
                                    } else {
                                        let win = app.win_texture(&ctx);
                                        ui.painter_at(r).image(
                                            win.id(),
                                            rect,
                                            egui::Rect::from_min_max(
                                                egui::Pos2::ZERO,
                                                egui::Pos2::new(1.0, 1.0),
                                            ),
                                            theme::MUTED,
                                        );
                                    }
                                });
                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new(if g.developer.is_empty() {
                                        "Epic Games".to_string()
                                    } else {
                                        g.developer.clone()
                                    })
                                    .italics()
                                    .size(13.5)
                                    .color(theme::MUTED),
                                );
                                ui.add_space(12.0);
                                match app.epic_desc.get(&g.app_name) {
                                    // The catalog sometimes echoes the title; that reads
                                    // as nothing, so keep the honest copy instead.
                                    Some(desc)
                                        if !desc.is_empty()
                                            && !desc
                                                .trim()
                                                .eq_ignore_ascii_case(&g.title.trim()) =>
                                    {
                                        // Keep the blurb to a few lines so the action row
                                        // stays visible without scrolling.
                                        let shown = shorten(desc, 380);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(shown)
                                                    .size(13.0)
                                                    .color(theme::TEXT),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    _ => {
                                        // A title Epic hands to another launcher cannot be
                                        // installed here, so do not tell the reader to press
                                        // an Install button that is disabled.
                                        let copy = if let Some(launcher) =
                                            info.as_ref().and_then(|i| i.external.clone())
                                        {
                                            format!(
                                                "Owned on Epic Games. Epic installs this one \
                                                 through {launcher}, so use that launcher to \
                                                 download it."
                                            )
                                        } else {
                                            "Owned on Epic Games. Installing uses legendary with \
                                             the login already on this PC. Nothing is bought here, \
                                             and no files move until you press Install."
                                                .to_string()
                                        };
                                        ui.add(egui::Label::new(small(copy)).wrap());
                                    }
                                }

                                ui.add_space(14.0);

                                let last = lib_game
                                    .as_ref()
                                    .map(|x| {
                                        match x.last_played {
                                            Some(0) | None => "Never".to_string(),
                                            Some(secs) => crate::paths::ago(secs),
                                        }
                                    })
                                    .unwrap_or_else(|| "Never".to_string());
                                ui.label(small(format!("Last played: {last}")));
                                ui.add_space(4.0);
                                let status = match &installed {
                                    Some(i) => format!(
                                        "Installed · {} · {}",
                                        crate::paths::human_bytes(i.size),
                                        i.platform
                                    ),
                                    None => "This game is not installed".to_string(),
                                };
                                ui.label(
                                    egui::RichText::new(status)
                                        .italics()
                                        .size(13.0)
                                        .color(theme::MUTED),
                                );
                                if let Some(launcher) =
                                    info.as_ref().and_then(|i| i.external.clone())
                                {
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Epic hands this install to {launcher}, so Igloo cannot download it."
                                        ))
                                        .size(13.0)
                                        .color(theme::MUTED),
                                    );
                                }
                                if busy {
                                    let secs = app
                                        .job
                                        .as_ref()
                                        .map(|(_, j)| j.lock().unwrap().started.elapsed().as_secs())
                                        .unwrap_or(0);
                                    let updating = app
                                        .job_meta
                                        .as_ref()
                                        .is_some_and(|m| m.kind == "Update");
                                    ui.add_space(6.0);
                                    ui.label(small(transfer_detail(app.progress, secs, updating)));
                                    let w = ui.available_width();
                                    let (rect, _) =
                                        ui.allocate_exact_size(egui::vec2(w, 4.0), Sense::hover());
                                    let painter = ui.painter();
                                    painter.rect_filled(
                                        rect,
                                        egui::CornerRadius::same(2),
                                        theme::WELL,
                                    );
                                    let frac = app
                                        .progress
                                        .filter(|p| p.known())
                                        .map(|p| (p.percent / 100.0).clamp(0.0, 1.0))
                                        .unwrap_or(0.0);
                                    if frac > 0.0 {
                                        let mut fill = rect;
                                        fill.set_width((rect.width() * frac).max(2.0));
                                        painter.rect_filled(
                                            fill,
                                            egui::CornerRadius::same(2),
                                            theme::WHITE,
                                        );
                                    }
                                }
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if busy {
                                        if ui
                                            .add(primary(&with(ic::STOP, "Stop")))
                                            .on_hover_text("Stop this transfer.")
                                            .clicked()
                                        {
                                            stop = true;
                                        }
                                    } else if running {
                                        ui.add_enabled(
                                            false,
                                            primary(&with(ic::DOWNLOAD, "Install")),
                                        )
                                        .on_disabled_hover_text(
                                            "Something else is running. Stop it first.",
                                        );
                                    } else if let (Some(id), true) =
                                        (lib_id.clone(), lib_game.is_some())
                                    {
                                        if ui
                                            .add(primary(&with(ic::PLAY, "Play")))
                                            .clicked()
                                        {
                                            play = Some(id);
                                        }
                                        if installed.is_some() {
                                            epic_update_button(
                                                ui,
                                                app,
                                                &g.app_name,
                                                &mut check,
                                                &mut update,
                                            );
                                            if ui
                                                .add(secondary(&with(ic::DISK, "Move…")))
                                                .on_hover_text(
                                                    "Move the installed files to another drive.",
                                                )
                                                .clicked()
                                            {
                                                move_ask = Some(g.app_name.clone());
                                            }
                                        }
                                    } else if installed.is_some() {
                                        if ui
                                            .add(primary(&with(ic::PLUS, "Add to library")))
                                            .on_hover_text(
                                                "Adds it to your shelf so you can tune and launch it.",
                                            )
                                            .clicked()
                                        {
                                            add = Some(g.app_name.clone());
                                        }
                                        epic_update_button(
                                            ui,
                                            app,
                                            &g.app_name,
                                            &mut check,
                                            &mut update,
                                        );
                                        if ui
                                            .add(secondary(&with(ic::DISK, "Move…")))
                                            .on_hover_text(
                                                "Move the installed files to another drive.",
                                            )
                                            .clicked()
                                        {
                                            move_ask = Some(g.app_name.clone());
                                        }
                                    } else if let Some(launcher) =
                                        info.as_ref().and_then(|i| i.external.clone())
                                    {
                                        // legendary refuses to download these ("has to be
                                        // installed via a third-party store") but can ask the
                                        // launcher to activate or run it, which is the same
                                        // route Heroic takes. The download happens there.
                                        if ui
                                            .add(primary(&with(
                                                ic::EXTERNAL,
                                                &format!("Open in {launcher}"),
                                            )))
                                            .on_hover_text(format!(
                                                "{launcher} installs and runs this game. Igloo can open it for you."
                                            ))
                                            .clicked()
                                        {
                                            app.epic_open_in_launcher(&g.app_name, &launcher);
                                        }
                                        if ui
                                            .add(secondary(&with(ic::DOWNLOAD, "Get the launcher")))
                                            .on_hover_text(format!(
                                                "Open the {launcher} download page."
                                            ))
                                            .clicked()
                                        {
                                            app.open_path(std::path::Path::new(
                                                crate::epic::launcher_download_url(&launcher),
                                            ));
                                        }
                                    } else {
                                        if ui
                                            .add(primary(&with(ic::DOWNLOAD, "Install")))
                                            .on_hover_text("Pick the folder and Wine prefix first.")
                                            .clicked()
                                        {
                                            ask = Some(g.app_name.clone());
                                        }
                                        if ui
                                            .add(secondary(&with(ic::CLOCK, "Add to queue")))
                                            .on_hover_text(
                                                "Line it up on the Downloads page without downloading now.",
                                            )
                                            .clicked()
                                        {
                                            app.queue_install(
                                                &g.app_name,
                                                if g.native { "Linux" } else { "Windows" },
                                            );
                                        }
                                    }
                                });
                            });
                    },
                );
                ui.add_space(gap);
                // Right: what it weighs and where it lives.
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        egui::Frame::new()
                            .fill(GLASS)
                            .stroke(Stroke::new(1.0, GLASS_LINE))
                            .corner_radius(egui::CornerRadius::same(10))
                            .inner_margin(Margin::same(18))
                            .show(ui, |ui| {
                                ui.set_min_width(right_w - 36.0);
                                section_title(ui, "Install info");
                                match &info {
                                    Some(i) => {
                                        info_row(
                                            app,
                                            ui,
                                            ic::DOWNLOAD,
                                            "Download size",
                                            crate::paths::human_bytes(i.download),
                                            None,
                                            None,
                                        );
                                        ui.add_space(8.0);
                                        info_row(
                                            app,
                                            ui,
                                            ic::DISK,
                                            "Install size",
                                            crate::paths::human_bytes(i.disk),
                                            None,
                                            None,
                                        );
                                    }
                                    None
                                        if app.epic_info_loading.as_deref()
                                            == Some(g.app_name.as_str()) =>
                                    {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(small("Asking Epic for the build sizes…"));
                                        });
                                    }
                                    None => {
                                        ui.label(small(
                                            "Epic did not report a build for this game yet.",
                                        ));
                                    }
                                }
                                ui.add_space(10.0);
                                ui.separator();
                                ui.add_space(6.0);
                                let brand = app.brand_texture(ui.ctx(), "Epic Games");
                                info_row(
                                    app,
                                    ui,
                                    ic::STOREFRONT,
                                    "Store",
                                    "Epic Games".to_string(),
                                    None,
                                    brand,
                                );
                                ui.add_space(8.0);
                                let version = installed
                                    .as_ref()
                                    .map(|i| i.version.clone())
                                    .filter(|v| !v.is_empty())
                                    .or_else(|| info.as_ref().map(|i| i.version.clone()))
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or_else(|| "unknown".to_string());
                                info_row(app, ui, ic::INFO, "Version", version, None, None);
                                ui.add_space(8.0);
                                // What is on disk is the honest answer; before an install we
                                // only know the platform Epic ships. The badge beside the
                                // value follows what it says.
                                let platform = installed
                                    .as_ref()
                                    .map(|i| i.platform.clone())
                                    .filter(|p| !p.is_empty())
                                    .unwrap_or_else(|| "Windows".to_string());
                                let platform_mark = if platform
                                    .eq_ignore_ascii_case("linux")
                                {
                                    Some(MarkKind::Tux)
                                } else {
                                    Some(MarkKind::Win)
                                };
                                info_row(
                                    app,
                                    ui,
                                    ic::CONTROLLER,
                                    "Platform",
                                    platform,
                                    platform_mark,
                                    None,
                                );
                                ui.add_space(8.0);
                                let place = match &installed {
                                    Some(i) => {
                                        crate::paths::scrub(&i.path.display().to_string())
                                    }
                                    None => {
                                        let base = crate::epic::install_dir(&app.s.epic_install_dir);
                                        let folder = if g.folder.is_empty() {
                                            g.app_name.clone()
                                        } else {
                                            g.folder.clone()
                                        };
                                        format!(
                                            "{}  (installs here)",
                                            crate::paths::scrub(
                                                &base.join(&folder).display().to_string()
                                            )
                                        )
                                    }
                                };
                                ui.add_space(8.0);
                                ui.add(egui::Label::new(small(place)).wrap());
                                ui.add_space(10.0);
                                ui.separator();
                                ui.add_space(4.0);
                                section_title(ui, "Compatibility");
                                ui.add_space(4.0);
                                // ProtonDB rates how the game runs through Proton; a
                                // native Linux build never does, the same rule the
                                // library banner follows.
                                if !g.native {
                                    let sum =
                                        steam_appid.and_then(|a| app.protondb.get(&a)).cloned();
                                    match sum {
                                        Some(sum) => ui.horizontal(|ui| {
                                            compat_label(app, ui, "ProtonDB");
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let mut line = sum.tier_label();
                                                    if sum.total > 0 {
                                                        line.push_str(&format!(
                                                            "  ·  {} reports",
                                                            sum.total
                                                        ));
                                                    }
                                                    ui.label(
                                                        egui::RichText::new(line)
                                                            .family(theme::semibold())
                                                            .size(13.5)
                                                            .color(sum.tier_color()),
                                                    );
                                                },
                                            );
                                        }),
                                        None if protondb_busy => ui.horizontal(|ui| {
                                            compat_label(app, ui, "ProtonDB");
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| ui.spinner(),
                                            );
                                        }),
                                        None => ui.horizontal(|ui| {
                                            compat_label(app, ui, "ProtonDB");
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let (text, tip) = if protondb_missing {
                                                        (
                                                            "No rating yet",
                                                            "ProtonDB has no reports for this game's Steam entry.",
                                                        )
                                                    } else {
                                                        (
                                                            "No Steam version",
                                                            "This title is not on Steam, so ProtonDB has no data for it.",
                                                        )
                                                    };
                                                    ui.label(
                                                        egui::RichText::new(text)
                                                            .family(theme::semibold())
                                                            .size(13.5)
                                                            .color(theme::MUTED),
                                                    )
                                                    .on_hover_text(tip);
                                                },
                                            );
                                        })
                                    };
                                    ui.add_space(8.0);
                                }
                                ui.horizontal(|ui| {
                                    compat_label(app, ui, "Anti-cheat");
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    match ac_status {
                                        Some(st) => {
                                            ui.label(
                                                egui::RichText::new(st.label())
                                                    .family(theme::semibold())
                                                    .size(13.5)
                                                    .color(st.color()),
                                            );
                                        }
                                        None => {
                                            ui.label(
                                                egui::RichText::new("Not listed")
                                                    .family(theme::semibold())
                                                    .size(13.5)
                                                    .color(theme::MUTED),
                                            )
                                            .on_hover_text(
                                                "AreWeAntiCheatYet only tracks games with an anti-cheat; this title is not in its list, so there is nothing to report.",
                                            );
                                        }
                                    }
                                    });
                                });
                            });
                    },
                );
            });
        });

    if back {
        app.epic_selected = None;
    }
    apply_epic_actions(app, &ctx, ask, check, update, play, add, move_ask, stop);
}

fn epic_page(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    // Read the library the first time this page is opened.
    if app.epic_games.is_empty() && !app.epic_fetching && app.epic_bin.is_some() {
        app.epic_refresh(&ctx);
    }
    let running = app
        .job
        .as_ref()
        .is_some_and(|(_, j)| j.lock().unwrap().running);

    ui.horizontal(|ui| {
        let mut titles = ui.vertical(|ui| {
            ui.label(theme::bold("Stores").size(22.0));
            let who = crate::app::shown_account_label(app)
                .map(|a| format!(" · signed in as {a}"))
                .unwrap_or_default();
            ui.label(small(format!(
                "Install games you already own, using that store's own login. Epic Games{who}."
            )));
        });
        titles.response = titles.response.on_hover_text(
            "Uses the legendary CLI with the login you already have. Nothing is purchased here.",
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Account switcher: the real sign-in lives in the browser, saved logins
            // swap with one click.
            let (chip, hover) = match crate::app::shown_account_label(app) {
                Some(name) => (with(ic::USER_CIRCLE, name.as_str()), "Switch or add Epic accounts"),
                None => (with(ic::USER_CIRCLE, "Sign in"), "Sign in to Epic Games"),
            };
            // Same button style as Refresh so it clearly reads as clickable; the
            // dropdown handles switching, adding and signing out.
            let account_resp = ui
                .add(secondary(&chip))
                .on_hover_text(hover);
            egui::Popup::menu(&account_resp).show(|ui| {
                ui.set_min_width(160.0);
                // The login can change outside the app (the webview flow, the
                // legendary CLI); sync the cached name from legendary's own file
                // when the menu opens, so the chip never drifts from reality.
                if let Some(name) = crate::epic::account() {
                    app.epic_account = Some(name);
                }
                if let Some(name) = crate::app::shown_account_label(app) {
                    ui.label(small(format!("Signed in as {name}")));
                    ui.separator();
                }
                let accounts = crate::epic::list_accounts();
                // The current login is matched by account id, not by name: names
                // come in slug variants and file names drift, ids never do.
                let current = crate::epic::current_account_id();
                for (slug, display, id) in &accounts {
                    if !id.is_empty() && current.as_deref() == Some(id.as_str()) {
                        continue;
                    }
                    let label = if app.s.streamer_mode {
                        "Saved account".to_string()
                    } else {
                        display.clone()
                    };
                    if ui.button(with(ic::USER_CIRCLE, label.as_str())).clicked() {
                        app.epic_switch_account(slug, &ctx);
                        ui.close();
                    }
                }
                if !accounts.is_empty() {
                    ui.separator();
                }
                if ui.button(with(ic::PLUS, "Add account…")).clicked() {
                    app.epic_open_signin(&ctx);
                    ui.close();
                }
                if app.epic_account.is_some()
                    && ui.button(with(ic::UNDO, "Sign out")).clicked()
                {
                    app.epic_sign_out(&ctx);
                    ui.close();
                }
            });
            if app.epic_bin.is_some()
                && ui
                    .add_enabled(
                        !app.epic_fetching,
                        secondary(&with(ic::REFRESH, "Refresh")),
                    )
                    .on_hover_text("Re-reads the library from your account.")
                    .clicked()
            {
                app.epic_refresh(&ctx);
            }
        });
    });
    ui.add_space(12.0);

    // Not installed yet: offer to install the tool, and explain the login.
    if app.epic_bin.is_none() {
        card(ui, |ui| {
            section_title(ui, "legendary is not installed");
            ui.add(egui::Label::new(small(
                "Downloads use legendary, a small open-source Epic client. It is free, and only \
                 downloads games your account already owns. Your existing login is reused.",
            )).wrap());
            ui.add_space(8.0);
            // A Flatpak cannot execute the host's legendary (its interpreter and
            // login live outside the runtime), so say that instead of offering an
            // install that could never work.
            if std::env::var_os("FLATPAK_ID").is_some() {
                ui.add(egui::Label::new(small(
                    "This Flatpak build cannot run legendary. Use the .deb or the AppImage \
                     if you want to install and update Epic games from here.",
                )).wrap());
                return;
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!running, primary(&with(ic::DOWNLOAD, "Install legendary")))
                    .on_hover_text("Installs legendary-gl with pipx (or pip --user).")
                    .clicked()
                {
                    app.epic_install_tool(&ctx);
                }
                ui.label(small(if crate::runner::which("pipx").is_some() {
                    "Using pipx."
                } else {
                    "Using pip --user."
                }));
            });
            ui.add_space(6.0);
            ui.label(small("Already have it somewhere else? Set its path in Settings › Epic Games."));
        });
        return;
    }
    if let Some(err) = app.epic_error.clone() {
        card(ui, |ui| {
            ui.label(egui::RichText::new(with(ic::WARNING, "Could not read the library")).color(theme::HEAD));
            ui.add(egui::Label::new(small(err.clone())).wrap());
            if !crate::epic::logged_in() {
                ui.add_space(8.0);
                ui.label(small(
                    "Sign in once in the browser and Igloo keeps using that login from here on.",
                ));
                if ui.add_enabled(!running, primary(&with(ic::USER_CIRCLE, "Sign in to Epic"))).clicked() {
                    app.epic_open_signin(&ctx);
                }
            }
        });
        return;
    }
    if app.epic_fetching && app.epic_games.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(small("Reading your Epic library…"));
        });
        return;
    }
    if app.epic_games.is_empty() {
        card(ui, |ui| {
            section_title(ui, "No games found");
            ui.add(egui::Label::new(small(if crate::epic::logged_in() {
                "Your account has no games in legendary's cache yet. Press Refresh, or run \
                 `legendary list-games` once in a terminal."
            } else {
                "Run `legendary auth` in a terminal to sign in, then press Refresh."
            })).wrap());
        });
        return;
    }

    // A picked game gets its own page; Back on that page clears the selection again.
    if let Some(sel) = app.epic_selected.clone() {
        if let Some(g) = app.epic_games.iter().find(|g| g.app_name == sel).cloned() {
            epic_game_page(app, ui, &g);
            return;
        }
        app.epic_selected = None;
    }

    // Search + counts.
    let needle = app.epic_filter.trim().to_lowercase();
    let mut shown: Vec<crate::epic::EpicGame> = app
        .epic_games
        .iter()
        .filter(|g| needle.is_empty() || g.title.to_lowercase().contains(&needle))
        .filter(|g| match app.epic_kind {
            crate::app::EpicKind::All => true,
            crate::app::EpicKind::NotInstalled => !g.installed,
        })
        .cloned()
        .collect();
    // Sort. Size uses legendary's cached `disk` (install size in bytes): games
    // without that cache fall to the bottom so untuned entries do not shuffle.
    let size_of = |g: &crate::epic::EpicGame| -> u64 {
        app.epic_info.get(&g.app_name).map(|i| i.disk).unwrap_or(0)
    };
    match app.epic_sort {
        crate::app::EpicSort::NameAsc => {
            shown.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        }
        crate::app::EpicSort::SizeDesc => {
            shown.sort_by(|a, b| {
                let (sa, sb) = (size_of(a), size_of(b));
                // 0 (unknown) sinks to the bottom either way.
                match (sa, sb) {
                    (0, 0) => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    (0, _) => std::cmp::Ordering::Greater,
                    (_, 0) => std::cmp::Ordering::Less,
                    (x, y) => y.cmp(&x),
                }
            });
        }
        crate::app::EpicSort::SizeAsc => {
            shown.sort_by(|a, b| {
                let (sa, sb) = (size_of(a), size_of(b));
                match (sa, sb) {
                    (0, 0) => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    (0, _) => std::cmp::Ordering::Greater,
                    (_, 0) => std::cmp::Ordering::Less,
                    (x, y) => x.cmp(&y),
                }
            });
        }
    }
    let installed = app.epic_games.iter().filter(|g| g.installed).count();
    ui.horizontal(|ui| {
        let resp = ui.add_sized(
            [320.0, 32.0],
            egui::TextEdit::singleline(&mut app.epic_filter)
                .hint_text("Search games you own")
                .desired_width(320.0),
        );
        if !app.epic_filter.is_empty()
            && ui
                .add_sized([32.0, 32.0], secondary(ic::X))
                .on_hover_text("Clear the search")
                .clicked()
        {
            app.epic_filter.clear();
        }
        let _ = resp;
        // Filter by what is actually known: what is on disk, and what we already track.
        let current = app.epic_kind;
        let label = match current {
            crate::app::EpicKind::All => "All games",
            crate::app::EpicKind::NotInstalled => "Not installed",
        };
        let kind_icon = |kind| match kind {
            crate::app::EpicKind::All => ic::LIBRARY,
            crate::app::EpicKind::NotInstalled => ic::DOWNLOAD,
        };
        let filter_btn = ui
            .add_sized(
                [156.0, 32.0],
                secondary(&with(kind_icon(current), label)),
            )
            .on_hover_text("Filter the shelf");
        egui::Popup::menu(&filter_btn).show(|ui| {
            ui.set_min_width(200.0);
            // Only two states matter here: installed games are already in the library
            // sidebar, so a filter for them would be dead weight.
            for (kind, text) in [
                (crate::app::EpicKind::All, "All games"),
                (crate::app::EpicKind::NotInstalled, "Not installed"),
            ] {
                let selected = kind == current;
                let row = if selected {
                    theme::primary(&with(ic::CHECK, text))
                } else {
                    theme::secondary(&with(kind_icon(kind), text))
                };
                if ui.add_sized([ui.available_width(), 30.0], row).clicked() {
                    app.epic_kind = kind;
                    ui.close();
                }
            }
        });
        // Sort. Name A-Z is the default; size uses legendary's cached disk size.
        let cur_sort = app.epic_sort;
        let (sort_icon, sort_label) = match cur_sort {
            crate::app::EpicSort::NameAsc => (ic::SORT, "Name A-Z"),
            crate::app::EpicSort::SizeDesc => (ic::SORT_DESC, "Size: largest"),
            crate::app::EpicSort::SizeAsc => (ic::SORT_ASC, "Size: smallest"),
        };
        let sort_btn = ui
            .add_sized([168.0, 32.0], secondary(&with(sort_icon, sort_label)))
            .on_hover_text("Sort the shelf");
        egui::Popup::menu(&sort_btn).show(|ui| {
            ui.set_min_width(220.0);
            for (sort, icon, text) in [
                (crate::app::EpicSort::NameAsc, ic::SORT, "Name A-Z"),
                (crate::app::EpicSort::SizeDesc, ic::SORT_DESC, "Size: largest first"),
                (crate::app::EpicSort::SizeAsc, ic::SORT_ASC, "Size: smallest first"),
            ] {
                let selected = sort == cur_sort;
                let row = if selected {
                    theme::primary(&with(ic::CHECK, text))
                } else {
                    theme::secondary(&with(icon, text))
                };
                if ui.add_sized([ui.available_width(), 30.0], row).clicked() {
                    app.epic_sort = sort;
                    ui.close();
                }
            }
        });
        ui.label(small(format!(
            "{} of {} game{}{}",
            shown.len(),
            app.epic_games.len(),
            if app.epic_games.len() == 1 { "" } else { "s" },
            if installed > 0 {
                format!(" · {installed} installed")
            } else {
                String::new()
            }
        )));
    });
    ui.add_space(8.0);

    // Actions are collected here and run at the end so `app` is free to mutate.
    let mut ask: Option<String> = None;
    let mut check: Option<String> = None;
    let mut update: Option<String> = None;
    let mut play: Option<String> = None;
    let mut add: Option<String> = None;
    let mut move_ask: Option<String> = None;
    let mut stop = false;

    if shown.is_empty() {
        ui.label(small("Nothing matches that search."));
        apply_epic_actions(app, &ctx, ask, check, update, play, add, move_ask, stop);
        return;
    }

    let job = app.job.as_ref().map(|(id, j)| (id.clone(), j.clone()));
    egui::ScrollArea::vertical()
        .id_salt("epic_list")
        .max_height((ui.available_height() - 10.0).max(200.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // A shelf of covers, the way a store lays out a library, instead of wide rows.
            // Tiles stretch a little beyond the minimum so no dead margin is left at the
            // right edge of a row.
            const GAP: f32 = 12.0;
            const MIN_TILE_W: f32 = 148.0;
            let avail = ui.available_width();
            let cols = (((avail + GAP) / (MIN_TILE_W + GAP)).floor() as usize).max(1);
            let tile_w = ((avail + GAP) / cols as f32 - GAP).clamp(MIN_TILE_W, 220.0);
            let cover_h = tile_w * 1.45;
            let tile_h = cover_h + 38.0;
            for chunk in shown.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for g in chunk {
                        let art_id = format!("epic:{}", g.app_name);
                        // Only ask for covers the shelf is actually showing; off-screen ones wait.
                        let probe =
                            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(tile_w, tile_h));
                        if ui.is_rect_visible(probe) {
                            app.ensure_cover(&art_id, &g.title, None, &art_id, &ctx);
                        }
                        let active = job
                            .as_ref()
                            .is_some_and(|(id, j)| *id == art_id && j.lock().unwrap().running);
                        let is_selected =
                            app.epic_selected.as_deref() == Some(g.app_name.as_str());
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(tile_w, tile_h), Sense::click());
                        let p = ui.painter_at(rect);
                        let cover =
                            egui::Rect::from_min_size(rect.min, egui::vec2(tile_w, cover_h));
                        p.rect_filled(cover, egui::CornerRadius::same(8), theme::WELL);
                        match app.art.get(&art_id) {
                            Some(crate::app::ArtState::Ready(tex)) => {
                                let img = tex.size_vec2();
                                let scale = (cover.width() / img.x).max(cover.height() / img.y);
                                let uv = egui::Rect::from_center_size(
                                    egui::pos2(0.5, 0.5),
                                    egui::vec2(
                                        (cover.width() / (img.x * scale)).min(1.0),
                                        (cover.height() / (img.y * scale)).min(1.0),
                                    ),
                                );
                                p.add(egui::Shape::image(tex.id(), cover, uv, Color32::WHITE));
                            }
                            _ => {
                                let letter = g
                                    .title
                                    .chars()
                                    .find(|c| c.is_alphanumeric())
                                    .map(|c| c.to_ascii_uppercase().to_string())
                                    .unwrap_or_default();
                                p.text(
                                    cover.center(),
                                    egui::Align2::CENTER_CENTER,
                                    letter,
                                    egui::FontId::new(44.0, theme::semibold()),
                                    theme::FAINT,
                                );
                            }
                        }
                        if active || is_selected {
                            p.rect_stroke(
                                cover,
                                egui::CornerRadius::same(8),
                                Stroke::new(2.0, theme::WHITE),
                                egui::StrokeKind::Inside,
                            );
                        } else if resp.hovered() {
                            p.rect_stroke(
                                cover,
                                egui::CornerRadius::same(8),
                                Stroke::new(1.5, theme::LINE),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let font = egui::FontId::new(13.5, theme::semibold());
                        let name = fit_text(&p, &g.title, font.clone(), tile_w);
                        p.text(
                            egui::pos2(cover.left(), cover.bottom() + 7.0),
                            egui::Align2::LEFT_TOP,
                            &name,
                            font,
                            theme::HEAD,
                        );
                        let status = if active {
                            match app.progress.filter(|p| p.known()) {
                                Some(p) if p.percent > 0.0 => format!("{:.0}%", p.percent),
                                Some(p) => format!("{}", crate::paths::human_bytes(p.downloaded)),
                                None => "Working…".to_string(),
                            }
                        } else if g.installed {
                            with(ic::CHECK_CIRCLE, "Installed")
                        } else {
                            String::new()
                        };
                        // Second line under the cover: a penguin for a Linux build or the
                        // flag for Windows, then the live status. Both keep their own slot so
                        // native and Windows tiles still line up with each other.
                        let mut status_x = cover.left();
                        {
                            let (mark_w, mark_h) = if g.native { (9.5, 12.5) } else { (12.0, 12.0) };
                            let mark_y = 24.5;
                            let mark = egui::Rect::from_min_size(
                                egui::pos2(status_x, cover.bottom() + mark_y),
                                egui::vec2(mark_w, mark_h),
                            );
                            if g.native {
                                ic::paint_tux(&p, mark, theme::MUTED, theme::BG);
                            } else {
                                let win = app.win_texture(&ctx);
                                p.image(
                                    win.id(),
                                    mark,
                                    egui::Rect::from_min_max(
                                        egui::Pos2::ZERO,
                                        egui::Pos2::new(1.0, 1.0),
                                    ),
                                    theme::MUTED,
                                );
                            }
                            status_x += mark_w + 5.0;
                        }
                        if !status.is_empty() {
                            p.text(
                                egui::pos2(status_x, cover.bottom() + 24.0),
                                egui::Align2::LEFT_TOP,
                                &status,
                                egui::FontId::proportional(11.5),
                                theme::MUTED,
                            );
                        }
                        // One click selects (the band above shows the details), double-click acts.
                        if resp.clicked() {
                            app.epic_open(&g.app_name, &ctx);
                        }
                        if resp.double_clicked() {
                            if active {
                                stop = true;
                            } else if !running {
                                if let Some(id) = app
                                    .lib
                                    .games
                                    .iter()
                                    .find(|x| x.source_key == art_id)
                                    .map(|x| x.id.clone())
                                {
                                    play = Some(id);
                                } else if g.installed {
                                    add = Some(g.app_name.clone());
                                } else {
                                    ask = Some(g.app_name.clone());
                                }
                            }
                        }
                        // Right-click: the same actions without having to open the band.
                        let in_lib_id = app
                            .lib
                            .games
                            .iter()
                            .find(|x| x.source_key == art_id)
                            .map(|x| x.id.clone());
                        let installed_path = app
                            .epic_installed
                            .iter()
                            .find(|i| i.app_name == g.app_name)
                            .map(|i| i.path.clone());
                        resp.context_menu(|ui| {
                            ui.set_min_width(205.0);
                            if ui
                                .add(secondary(&with(ic::INFO, "Show details")))
                                .clicked()
                            {
                                app.epic_selected = Some(g.app_name.clone());
                                ui.close();
                            }
                            ui.separator();
                            if active {
                                if ui
                                    .add(secondary(&with(ic::STOP, "Stop downloading")))
                                    .clicked()
                                {
                                    stop = true;
                                    ui.close();
                                }
                            } else if let Some(id) = &in_lib_id {
                                if ui.add(secondary(&with(ic::PLAY, "Play"))).clicked() {
                                    play = Some(id.clone());
                                    ui.close();
                                }
                            } else if g.installed {
                                if ui
                                    .add(secondary(&with(ic::PLUS, "Add to library")))
                                    .clicked()
                                {
                                    add = Some(g.app_name.clone());
                                    ui.close();
                                }
                            }
                            if g.installed && !running && !active {
                                let has_update = app.epic_update_avail.contains_key(&g.app_name);
                                let queued = has_update
                                    && app.lib.queue.iter().any(|q| {
                                        q.store == "Epic Games" && q.app_name == g.app_name
                                    });
                                let (update_label, update_icon) = if !has_update {
                                    ("Check for updates", ic::REFRESH)
                                } else if queued {
                                    ("Start update", ic::PLAY)
                                } else {
                                    ("Queue update", ic::DOWNLOAD)
                                };
                                if ui.add(secondary(&with(update_icon, update_label))).clicked() {
                                    if has_update {
                                        update = Some(g.app_name.clone());
                                    } else {
                                        check = Some(g.app_name.clone());
                                    }
                                    ui.close();
                                }
                                if ui
                                    .add(secondary(&with(ic::DISK, "Move to another drive…")))
                                    .clicked()
                                {
                                    move_ask = Some(g.app_name.clone());
                                    ui.close();
                                }
                            }
                            if let Some(dir) = &installed_path {
                                if ui
                                    .add(secondary(&with(ic::FOLDER, "Open install folder")))
                                    .clicked()
                                {
                                    app.open_path(dir);
                                    ui.close();
                                }
                            } else if !running {
                                if ui
                                    .add(secondary(&with(ic::DOWNLOAD, "Download…")))
                                    .clicked()
                                {
                                    ask = Some(g.app_name.clone());
                                    ui.close();
                                }
                            }
                        });
                        if active {
                            resp.on_hover_text("Running. Double-click to stop.");
                        } else if running {
                            resp.on_hover_text("Something else is running. Stop it first.");
                        } else {
                            resp.on_hover_text(
                                "Click to open this game, right-click for more.",
                            );
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });

    apply_epic_actions(app, &ctx, ask, check, update, play, add, move_ask, stop);
}

/// One line of real transfer numbers: percentage, bytes pulled, speed, disk load, ETA.
/// Falls back to the elapsed time while a tool reports nothing parseable.
fn transfer_detail(p: Option<crate::epic::Progress>, secs: u64, updating: bool) -> String {
    let Some(p) = p else {
        return format!("Running for {}", crate::paths::hms(secs));
    };
    if !p.known() && (p.verifying || (updating && secs >= 15)) {
        // An adopted or older install has to be hashed before it can be patched. legendary
        // prints no percentages for that pass, so name it rather than showing a dead bar.
        return format!(
            "Checking the files already installed before patching. Epic reports no percentage for this pass  ·  Running for {}",
            crate::paths::hms(secs)
        );
    }
    if !p.known() {
        return format!("Running for {}", crate::paths::hms(secs));
    }
    let mut bits = vec![format!("{:.1}%", p.percent)];
    if p.downloaded > 0 {
        bits.push(format!("{} downloaded", crate::paths::human_bytes(p.downloaded)));
    }
    if p.down_speed > 0.0 {
        bits.push(crate::paths::human_rate(p.down_speed));
    }
    if p.write_speed > 0.0 {
        bits.push(format!("Disk {}", crate::paths::human_rate(p.write_speed)));
    }
    if let Some(eta) = p.eta_secs.filter(|e| *e > 0) {
        bits.push(format!("ETA {}", crate::paths::hms(eta)));
    }
    bits.join("  ·  ")
}

/// Downloads: what is running now, and what already finished. Same idea as Heroic's page,
/// but only ever reporting what the launcher actually knows (no invented transfer speeds).
fn downloads_page(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let running = app.job.as_ref().map(|(id, j)| {
        let j = j.lock().unwrap();
        (id.clone(), j.running, j.stage.clone(), j.started.elapsed().as_secs())
    });
    let active = running.as_ref().filter(|(_, r, _, _)| *r).cloned();

    ui.horizontal(|ui| {
        ui.label(theme::bold("Downloads").size(22.0));
        ui.add_space(4.0);
        ui.label(small("Games installing or updating, and where they landed."));
    });
    ui.add_space(10.0);

    // The transfer band: the job in flight with its real numbers, or a quiet "nothing is running".
    let progress = app.progress;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                match &active {
                    Some((_, _, stage, secs)) => {
                        ui.label(theme::bold(stage.clone()).size(16.0));
                        let updating = app
                            .job_meta
                            .as_ref()
                            .is_some_and(|m| m.kind == "Update");
                        ui.label(small(transfer_detail(progress, *secs, updating)));
                    }
                    None => {
                        ui.label(theme::bold("No transfers running").size(16.0));
                        ui.label(small("Start a download on the Stores page."));
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active.is_some() && ui.add(secondary(&with(ic::STOP, "Stop"))).clicked() {
                    app.stop_running();
                }
            });
        });
        ui.add_space(8.0);
        // Bar: a real percentage when the tool reports one, otherwise an honest idle sweep.
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 6.0),
            Sense::hover(),
        );
        ui.painter().rect_filled(rect, egui::CornerRadius::same(3), theme::WELL);
        if active.is_some() {
            match progress.filter(|p| p.known()) {
                Some(p) => {
                    let w = rect.width() * (p.percent / 100.0).clamp(0.0, 1.0);
                    let bar = egui::Rect::from_min_size(
                        rect.min,
                        egui::vec2(w.max(2.0), 6.0),
                    );
                    ui.painter()
                        .rect_filled(bar, egui::CornerRadius::same(3), theme::HEAD);
                }
                None => {
                    let t = (ctx.input(|i| i.time) as f32 * 0.35).fract();
                    let w = rect.width() * 0.28;
                    let x = rect.left() + (rect.width() + w) * t - w;
                    let bar = egui::Rect::from_min_size(
                        egui::pos2(x.max(rect.left()), rect.center().y - 3.0),
                        egui::vec2(w, 6.0),
                    )
                    .intersect(rect);
                    ui.painter()
                        .rect_filled(bar, egui::CornerRadius::same(3), theme::HEAD);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    });

    ui.add_space(16.0);
    let gap = 14.0;
    const C_DATE: f32 = 132.0;
    const C_TYPE: f32 = 78.0;
    const C_STORE: f32 = 112.0;
    const C_ACT: f32 = 132.0;
    // The title is the only flexible column, but it must not balloon: cap it so the date,
    // type, store and action columns stay next to it instead of drifting to the far right.
    let free = ui.available_width() - C_DATE - C_TYPE - C_STORE - C_ACT - gap * 4.0;
    let title_w = free.clamp(150.0, 420.0);

    // ---- Queued ----
    section_title(ui, "Queued");
    let mut stopped = false;
    let mut start_now: Option<String> = None;
    let mut drop_one: Option<String> = None;
    let queued = app.lib.queue.clone();
    let busy = active.is_some();
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            head_cell(ui, title_w, "Game Title");
            head_cell(ui, C_DATE, "Added at");
            head_cell(ui, C_TYPE, "Type");
            head_cell(ui, C_STORE, "Store");
            head_cell(ui, C_ACT, "Action");
        });
        row_line(ui);
        let mut any = false;
        if let (Some((_, _, stage, _)), Some(meta)) = (&active, &app.job_meta) {
            any = true;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                cell(ui, title_w, 46.0, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(theme::bold(meta.title.clone()).size(14.5));
                        let sub = match app.progress.filter(|p| p.known()) {
                            Some(p) if p.down_speed > 0.0 => format!(
                                "{:.1}%  ·  {}",
                                p.percent,
                                crate::paths::human_rate(p.down_speed)
                            ),
                            Some(p) => format!("{:.1}%", p.percent),
                            None => stage.clone(),
                        };
                        ui.label(small(sub));
                    });
                });
                cell(ui, C_DATE, 46.0, |ui| ui.label(small("now")));
                cell(ui, C_TYPE, 46.0, |ui| ui.label(small(meta.kind.clone())));
                cell(ui, C_STORE, 46.0, |ui| ui.label(small(meta.store.clone())));
                cell(ui, C_ACT, 46.0, |ui| {
                    if ui.add(secondary(&with(ic::STOP, "Stop"))).clicked() {
                        stopped = true;
                    }
                });
            });
        }
        // Everything waiting: each one starts only when asked, or by itself if the user
        // turned auto-start on in Settings.
        for q in &queued {
            any = true;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                cell(ui, title_w, 46.0, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(theme::bold(q.title.clone()).size(14.5));
                        let sub = if q.kind == "Update" && !q.version.is_empty() {
                            format!("Waiting to update to {}", q.version)
                        } else {
                            "Waiting to download".to_string()
                        };
                        ui.label(small(sub));
                    });
                });
                let added = if q.added > 0 {
                    crate::paths::date(q.added)
                } else {
                    "now".to_string()
                };
                cell(ui, C_DATE, 46.0, |ui| ui.label(small(added)));
                cell(ui, C_TYPE, 46.0, |ui| ui.label(small(q.kind.clone())));
                cell(ui, C_STORE, 46.0, |ui| ui.label(small(q.store.clone())));
                cell(ui, C_ACT, 46.0, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui
                            .add_enabled(!busy, secondary(&with(ic::PLAY, "Start")))
                            .on_hover_text("Download it now.")
                            .clicked()
                        {
                            start_now = Some(q.app_name.clone());
                        }
                        if ui
                            .add(secondary(ic::X))
                            .on_hover_text("Remove from the queue")
                            .clicked()
                        {
                            drop_one = Some(q.app_name.clone());
                        }
                    });
                });
            });
        }
        if !any {
            ui.add_space(10.0);
            ui.label(small("Nothing in the queue. Check for updates on the Stores page to add one."));
            ui.add_space(10.0);
        }
    });
    if stopped {
        app.stop_running();
    }
    if let Some(name) = drop_one {
        app.remove_queued(&name);
    }
    if let Some(name) = start_now {
        app.start_queued(&name, &ctx);
    }

    // ---- Completed ----
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.label(theme::bold("Completed").size(17.0));
        // An explicit child width, so the button ends at the page's right edge instead of
        // borrowing the panel's un-padded rect.
        let w = (ui.available_width() - PAD_X as f32).max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(w, 30.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                let has = !app.lib.downloads.is_empty();
                if ui
                    .add_enabled(has, secondary(&with(ic::TRASH, "Clear list")))
                    .on_hover_text("Forgets this history. Nothing is deleted from disk.")
                    .clicked()
                {
                    app.clear_downloads();
                }
            },
        );
    });
    ui.add_space(4.0);

    let items = app.lib.downloads.clone();
    let mut play: Option<String> = None;
    let mut add: Option<String> = None;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            head_cell(ui, title_w, "Game Title");
            head_cell(ui, C_DATE, "Finished at");
            head_cell(ui, C_TYPE, "Type");
            head_cell(ui, C_STORE, "Store");
            head_cell(ui, C_ACT, "Action");
        });
        row_line(ui);
        if items.is_empty() {
            ui.add_space(10.0);
            ui.label(small("Nothing downloaded yet. Installs you start on the Stores page show up here."));
            ui.add_space(10.0);
            return;
        }
        for (i, d) in items.iter().enumerate() {
            let key = format!("epic:{}", d.app_name);
            app.ensure_cover(&key, &d.title, None, &key, &ctx);
            let existing = app
                .lib
                .games
                .iter()
                .find(|g| g.source_key == key)
                .map(|g| g.id.clone());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                cell(ui, title_w, 54.0, |ui| {
                    // A 36x48 thumb, the way a store lists a purchase.
                    match app.art.get(&key) {
                        Some(crate::app::ArtState::Ready(tex)) => {
                            ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(
                                    tex.id(),
                                    egui::vec2(36.0, 48.0),
                                ))
                                .corner_radius(egui::CornerRadius::same(4)),
                            );
                        }
                        _ => {
                            let (r, _) =
                                ui.allocate_exact_size(egui::vec2(36.0, 48.0), Sense::hover());
                            ui.painter().rect_filled(r, egui::CornerRadius::same(4), theme::WELL);
                        }
                    }
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(theme::bold(d.title.clone()).size(14.5)).truncate());
                        let size = if d.size > 0 {
                            crate::paths::human_bytes(d.size)
                        } else {
                            "unknown".to_string()
                        };
                        ui.label(small(format!("{size} | {}", d.platform)));
                    });
                });
                cell(ui, C_DATE, 54.0, |ui| {
                    ui.label(small(crate::paths::date(d.finished)));
                });
                cell(ui, C_TYPE, 54.0, |ui| ui.label(small(d.kind.clone())));
                cell(ui, C_STORE, 54.0, |ui| ui.label(small(d.store.clone())));
                cell(ui, C_ACT, 54.0, |ui| {
                    if existing.is_some() {
                        let btn = egui::Button::new(
                            RichText::new(ic::PLAY).color(theme::BLACK).size(15.0),
                        )
                        .fill(theme::WHITE)
                        .stroke(Stroke::NONE)
                        .corner_radius(egui::CornerRadius::same(16))
                        .min_size(egui::vec2(32.0, 32.0));
                        if ui.add(btn).on_hover_text("Play").clicked() {
                            play = existing.clone();
                        }
                    } else if ui
                        .add(secondary(&with(ic::PLUS, "Add")))
                        .on_hover_text("Adds it to your library so you can tune and play it.")
                        .clicked()
                    {
                        add = Some(d.app_name.clone());
                    }
                });
            });
            if i + 1 < items.len() {
                row_line(ui);
            }
        }
    });

    if let Some(id) = play {
        app.play(&id, &ctx);
    }
    if let Some(app_name) = add {
        app.add_epic_game(&app_name, true);
    }
}

fn head_cell(ui: &mut egui::Ui, w: f32, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(w, 18.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(w, 18.0));
            ui.label(theme::bold(text).size(13.0));
        },
    );
}

fn cell<R>(
    ui: &mut egui::Ui,
    w: f32,
    h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) {
    ui.allocate_ui_with_layout(
        egui::vec2(w, h),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(w, h));
            add(ui);
        },
    );
}

fn row_line(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    let y = ui.cursor().min.y;
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme::CARD_LINE));
    ui.add_space(8.0);
}

/// A path text field. In streamer mode it shows a masked path and refuses edits, so a
/// screenshot can never carry the user's home folder.
fn path_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    value: &mut String,
    hint: &str,
    mono: bool,
    hidden: bool,
) -> bool {
    if hidden {
        // Same framed box as the editable field, just read-only, so the row keeps its
        // shape and a long path is clipped inside the box instead of spilling left
        // over the row's description.
        let mut shown = crate::paths::scrub(value);
        let mut edit = egui::TextEdit::singleline(&mut shown)
            .hint_text(hint)
            .interactive(false)
            .text_color(theme::MUTED);
        if mono {
            edit = edit.font(egui::TextStyle::Monospace);
        }
        ui.add_sized(size, edit)
            .on_hover_text("Hidden by Streamer mode. Turn it off in Settings to edit this path.");
        false
    } else {
        let mut edit = egui::TextEdit::singleline(value).hint_text(hint);
        if mono {
            edit = edit.font(egui::TextStyle::Monospace);
        }
        ui.add_sized(size, edit).changed()
    }
}

fn settings_page(app: &mut App, ui: &mut egui::Ui) {
    ui.label(theme::bold("Settings").size(26.0));
    ui.label(small("Clean Linux runner, display, and automatic hardware tuning preferences."));
    ui.add_space(14.0);

    // One shared control-column width keeps every dropdown and text field the same size, so
    // nothing grows to fit its text and the Browse buttons line up down the page.
    const CTRL_W: f32 = 280.0;
    // Make every text field honour CTRL_W: egui otherwise sizes them from `text_edit_width`
    // (320), which would override `add_sized` and misalign rows with a button beside them.
    ui.spacing_mut().text_edit_width = CTRL_W;
    let mut changed = false;
    let ctx = ui.ctx().clone();

    let mut area = egui::ScrollArea::vertical().id_salt("settings_scroll");
    // Verification aid: jump to a given scroll offset so a self-shot can prove lower cards render.
    if let Some(off) = std::env::var("LAUNCHER_SHOT_EPIC")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        area = area.vertical_scroll_offset(off);
    }
    area.show(ui, |ui| {
        card(ui, |ui| {
            section_title(ui, "Runner & Tools");
            let current_runner = if app.s.runner.is_empty() {
                app.runners
                    .first()
                    .map(|r| format!("Automatic ({})", r.name))
                    .unwrap_or_else(|| "None found".into())
            } else {
                app.runners
                    .iter()
                    .find(|r| r.id == app.s.runner)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| "Missing runner".into())
            };
            row(ui, "Default Proton / Wine", "Proton Experimental, CachyOS, and GE-Proton are ranked first automatically.", |ui| {
                egui::ComboBox::from_id_salt("def_runner")
                    .selected_text(current_runner)
                    .width(CTRL_W)
                    .show_ui(ui, |ui| {
                        changed |= ui
                            .selectable_value(&mut app.s.runner, String::new(), "Automatic")
                            .changed();
                        for r in &app.runners {
                            changed |= ui
                                .selectable_value(&mut app.s.runner, r.id.clone(), r.name.clone())
                                .changed();
                        }
                    });
                if ui.add(secondary(&with(ic::REFRESH, "Look again"))).clicked() {
                    app.refresh_discovery(&ctx);
                }
            });
            check_line(
                ui,
                Some(if app.runners.is_empty() {
                    Err("No Proton or Wine found yet. Install Proton-CachyOS or GE-Proton below.".into())
                } else {
                    Ok(format!(
                        "Found {} runner(s) (active: {})",
                        app.runners.len(),
                        app.runners[0].name
                    ))
                }),
            );
            ui.add_space(4.0);

            row(ui, "Proton launch method", "umu-run uses Steam Linux Runtime when installed.", |ui| {
                egui::ComboBox::from_id_salt("launch_method")
                    .selected_text(app.s.method.label())
                    .width(CTRL_W)
                    .show_ui(ui, |ui| {
                        for m in Method::ALL {
                            changed |= ui
                                .selectable_value(&mut app.s.method, m, m.label())
                                .changed();
                        }
                    });
            });
            match crate::runner::umu_run() {
                Some(p) => check_line(
                    ui,
                    Some(Ok(format!("umu-run found at {}", crate::paths::scrub(&p.display().to_string())))),
                ),
                None => missing_dep(app, ui, crate::deps::Dep::Umu),
            }
            match app.system.as_ref().and_then(|s| s.net_backend) {
                Some(b) => check_line(ui, Some(Ok(format!("Network isolation found: {}", b.label())))),
                None => missing_dep(app, ui, crate::deps::Dep::Bubblewrap),
            }
            if !crate::dialogs::available() {
                missing_dep(app, ui, crate::deps::Dep::Zenity);
            }
            ui.add_space(4.0);

            row(ui, "Default prefixes folder", "Leave blank for ~/.local/share/igloo/prefixes.", |ui| {
                changed |= {
                let hidden = app.s.streamer_mode;
                path_field(
                    ui,
                    egui::vec2(CTRL_W, 32.0),
                    &mut app.s.prefixes_dir,
                    "Default XDG data folder",
                    false,
                    hidden,
                )
            };
                if ui.add(secondary("Browse…")).clicked() {
                    app.pick(
                        Target::PrefixesDir,
                        PickKind::Folder,
                        "Choose Wine prefixes folder",
                        None,
                        None,
                        &ctx,
                    );
                }
            });
            ui.add_space(4.0);

            row(ui, "OptiScaler DLL / folder", "Optional path to OptiScaler.dll for upscaler injection.", |ui| {
                changed |= {
                let hidden = app.s.streamer_mode;
                path_field(
                    ui,
                    egui::vec2(CTRL_W, 32.0),
                    &mut app.s.optiscaler_path,
                    "~/.local/share/optiscaler",
                    false,
                    hidden,
                )
            };
                if ui.add(secondary("Browse…")).clicked() {
                    app.pick(
                        Target::OptiScalerPath,
                        PickKind::File,
                        "Choose OptiScaler.dll",
                        Some(("DLL", &["dll"])),
                        None,
                        &ctx,
                    );
                }
            });
            check_line(
                ui,
                Some(match crate::optiscaler::find_source(&app.s.optiscaler_path) {
                    Some(p) => Ok(format!("OptiScaler found at {}", crate::paths::scrub(&p.display().to_string()))),
                    None if !app.s.optiscaler_path.trim().is_empty() => {
                        Err("OptiScaler.dll was not found at that path.".into())
                    }
                    None => Err("OptiScaler.dll not found (optional: set a path or drop it in ~/.local/share/optiscaler).".into()),
                }),
            );
            optiscaler_download(app, ui);
            ui.add_space(4.0);

            row(ui, "Lossless.dll path", "Auto-detected from Steam if Lossless Scaling is installed.", |ui| {
                changed |= {
                let hidden = app.s.streamer_mode;
                path_field(
                    ui,
                    egui::vec2(CTRL_W, 32.0),
                    &mut app.s.lsfg_dll,
                    "Auto-detect",
                    false,
                    hidden,
                )
            };
                if ui.add(secondary("Browse…")).clicked() {
                    app.pick(
                        Target::LosslessDll,
                        PickKind::File,
                        "Choose Lossless.dll",
                        Some(("DLL", &["dll"])),
                        None,
                        &ctx,
                    );
                }
            });
            check_line(
                ui,
                Some({
                    let dll = if !app.s.lsfg_dll.trim().is_empty() {
                        let p = std::path::PathBuf::from(app.s.lsfg_dll.trim());
                        p.is_file().then_some(p)
                    } else {
                        crate::lsfg::find_dll()
                    };
                    match dll {
                        Some(p) => Ok(format!(
                            "Lossless.dll found ({})",
                            crate::paths::scrub(&p.display().to_string())
                        )),
                        None if !app.s.lsfg_dll.trim().is_empty() => {
                            Err("Lossless.dll was not found at that path.".into())
                        }
                        None => Err(
                            "Lossless.dll not found. Install Lossless Scaling in Steam or choose a file."
                                .into(),
                        ),
                    }
                }),
            );
            check_line(
                ui,
                Some(match crate::lsfg::find() {
                    Some(src @ crate::lsfg::Source::Host(_)) => Ok(format!(
                        "lsfg-vk {} found (host Vulkan layer{})",
                        if crate::lsfg::version(&src) == 2 { "2.x" } else { "1.x" },
                        if crate::lsfg::runs_in_32bit(&src) { ", 32-bit too" } else { "" }
                    )),
                    Some(crate::lsfg::Source::Flatpak(_)) => Ok("lsfg-vk found (Flatpak Vulkan layer)".into()),
                    None => Err("lsfg-vk Vulkan layer is not installed.".into()),
                }),
            );
        });

        ui.add_space(10.0);

        proton_manager_card(app, ui, &ctx);

        ui.add_space(10.0);

        desktop_card(app, ui);

        ui.add_space(10.0);

        card(ui, |ui| {
            section_title(ui, "Downloads");
            changed |= ui
                .checkbox(
                    &mut app.s.auto_start_downloads,
                    "Start queued downloads automatically",
                )
                .changed();
            ui.add(egui::Label::new(small(
                "Off by default: a detected update is queued on the Downloads page and waits for Start. Turn this on to begin it as soon as it is found.",
            )).wrap());
        });

        ui.add_space(10.0);

        card(ui, |ui| {
            section_title(ui, "Store Auto-Import & Hardware Tuning");
            changed |= ui
                .checkbox(&mut app.s.auto_import_stores, "Automatically import installed Steam and Heroic games on startup")
                .changed();
            let detected_hz = app.system.as_ref().and_then(|s| s.refresh_hz).unwrap_or(60);
            let hz_help = if app.specs_hidden() {
                "Auto-detect reads the display's refresh rate. Used for smart FPS caps.".to_string()
            } else {
                format!("Auto-detect uses the {detected_hz} Hz detected for this display. Used for smart FPS caps.")
            };
            row(ui, "Monitor refresh rate", &hz_help, |ui| {
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut app.s.refresh_hz)
                            .range(0..=500)
                            .custom_formatter(|n, _| {
                                if n <= 0.0 {
                                    "Auto-detect".to_string()
                                } else {
                                    format!("{n:.0} Hz")
                                }
                            })
                            .custom_parser(|s| {
                                let t = s.trim().to_ascii_lowercase();
                                if t.is_empty() || t.starts_with("auto") || t.starts_with("default") {
                                    Some(0.0)
                                } else {
                                    t.trim_end_matches(" hz").trim().parse::<f64>().ok()
                                }
                            }),
                    )
                    .changed();
            });
            changed |= ui
                .checkbox(&mut app.s.vrr, "Variable Refresh Rate (FreeSync / G-Sync): cap slightly below Hz")
                .changed();
            changed |= ui
                .checkbox(&mut app.s.auto_tune_on_add, "Automatically apply hardware-recommended settings to newly added games")
                .changed();
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(primary(&with(ic::LIGHTNING, "Re-apply recommended to all")))
                    .clicked()
                {
                    app.apply_recommended_all();
                }
                if ui
                    .add(secondary(&with(ic::REFRESH, "Import Steam & Heroic now")))
                    .clicked()
                {
                    app.import_stores_now();
                }
                if ui
                    .add(secondary(&with(ic::REFRESH, "Re-detect hardware")))
                    .clicked()
                {
                    app.refresh_discovery(&ctx);
                    app.notify("Re-scanning hardware, runners, and stores…", false);
                }
            });
        });

        ui.add_space(10.0);

        card(ui, |ui| {
            section_title(ui, "Streamer mode");
            changed |= ui
                .checkbox(&mut app.s.streamer_mode, "Hide personal details")
                .changed();
            ui.add(
                egui::Label::new(small(
                    "The Epic account reads Account, and your home folder shows as ~ in paths, \
                     live logs and notices. Path fields are read-only while this is on. For \
                     screenshots and streams.",
                ))
                .wrap(),
            );
            ui.add_space(6.0);
            ui.add_enabled_ui(app.s.streamer_mode, |ui| {
                changed |= ui
                    .checkbox(&mut app.s.hide_specs, "Hide system specs too")
                    .changed();
                ui.add(
                    egui::Label::new(small(
                        "CPU, GPU, RAM and refresh rate read Hidden in the top bar, the Overview \
                         and the tuning cards. Needs Hide personal details.",
                    ))
                    .wrap(),
                );
            });
        });

        ui.add_space(10.0);

        card(ui, |ui| {
            section_title(ui, "Cover art");
            changed |= ui
                .checkbox(
                    &mut app.s.fetch_art,
                    "Fetch cover art automatically (Steam and Epic, no API key needed)",
                )
                .changed();
            ui.add(
                egui::Label::new(small(
                    "On by default. Steam games load their cover from Steam's CDN and Epic games \
                     from the artwork Heroic already downloaded, exactly like Heroic does. Turn it \
                     off to keep the launcher fully offline. A free SteamGridDB key is only needed \
                     for a game that has no store artwork at all.",
                ))
                .wrap(),
            );
            if app.s.fetch_art {
                for dep in [crate::deps::Dep::Curl, crate::deps::Dep::Ffmpeg] {
                    if !dep.present() {
                        missing_dep(app, ui, dep);
                    }
                }
            }
            ui.add_space(6.0);
            changed |= ui
                .checkbox(
                    &mut app.s.fetch_icons,
                    "Show a game icon in the library list (opt-in)",
                )
                .changed();
            ui.add(
                egui::Label::new(small(
                    "Off by default. When on, each row gets a small square icon cut from the same \
                     store artwork as the cover. One extra download per game, cached next to it.",
                ))
                .wrap(),
            );
            ui.add_space(6.0);
            row(ui, "SteamGridDB key (optional)", "Only for titles with no store art.", |ui| {
                let edit = egui::TextEdit::singleline(&mut app.s.steamgriddb_key)
                    .password(true)
                    .font(egui::TextStyle::Monospace);
                let resp = ui.add(edit.desired_width(CTRL_W));
                if resp.changed() {
                    changed = true;
                    app.clear_art();
                }
            });
        });

        ui.add_space(10.0);

        card(ui, |ui| {
            section_title(ui, "Epic Games");
            let bin = app.epic_bin.clone().or_else(|| crate::epic::find(&app.s.epic_path));
            check_line(
                ui,
                Some(match &bin {
                    Some(p) => Ok(format!(
                        "legendary found at {}",
                        crate::paths::scrub(&p.display().to_string())
                    )),
                    None => Err("legendary not installed. Install it on the Stores page.".into()),
                }),
            );
            check_line(
                ui,
                Some(match crate::epic::account() {
                    Some(_) => Ok(format!(
                        "Signed in as {}",
                        crate::app::shown_account_label(app).unwrap_or_else(|| "Account".into())
                    )),
                    None => Err("No Epic login yet. Run `legendary auth` once in a terminal.".into()),
                }),
            );
            ui.add_space(6.0);
            row(ui, "Install folder", "Where Epic games are installed. Empty uses ~/Games/Epic.", |ui| {
                changed |= {
                    let hidden = app.s.streamer_mode;
                    path_field(
                        ui,
                        egui::vec2(CTRL_W, 32.0),
                        &mut app.s.epic_install_dir,
                        "~/Games/Epic",
                        false,
                        hidden,
                    )
                };
                if ui.add(secondary("Browse…")).clicked() {
                    if let Some(p) = crate::dialogs::pick(
                        crate::dialogs::PickKind::Folder,
                        "Choose the folder Epic games are installed to",
                        None,
                        None,
                    ) {
                        app.s.epic_install_dir = p.display().to_string();
                        changed = true;
                    }
                }
            });
            row(ui, "legendary path", "Only needed when it is not on PATH.", |ui| {
                changed |= {
                    let hidden = app.s.streamer_mode;
                    path_field(
                        ui,
                        egui::vec2(CTRL_W, 32.0),
                        &mut app.s.epic_path,
                        "find it automatically",
                        false,
                        hidden,
                    )
                };
                if ui.add(secondary("Browse…")).clicked() {
                    if let Some(p) = crate::dialogs::pick(
                        crate::dialogs::PickKind::File,
                        "Choose the legendary binary",
                        None,
                        None,
                    ) {
                        app.s.epic_path = p.display().to_string();
                        changed = true;
                    }
                }
            });
            // Verification aid for self-shots: scroll this card into view so the screenshot can
            // prove it renders. Never active in normal use.
        });
    });

    if changed {
        app.s.save();
    }
}

fn desktop_card(app: &mut App, ui: &mut egui::Ui) {
    card(ui, |ui| {
        section_title(ui, "Start menu & taskbar");
        ui.label(small(
            "Two independent shortcuts: one in your applications menu, one pinned to the taskbar. \
             The taskbar button also adds the menu entry first, because the panel can only pin an \
             app it already knows about.",
        ));
        ui.add_space(8.0);

        let installed = crate::desktop::installed();
        let pinned = crate::desktop::taskbar_pinned();

        ui.horizontal_wrapped(|ui| {
            ui.label(theme::bold("Start menu").size(15.0));
            check_line(
                ui,
                Some(if installed {
                    Ok("In your applications menu".into())
                } else {
                    Err("Not added yet".into())
                }),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let label = if installed { "Update menu entry" } else { "Add to start menu" };
            if ui.add(primary(&with(ic::DESKTOP, label))).clicked() {
                match crate::desktop::install() {
                    Ok(_) => app.notify("Added to your applications menu.", false),
                    Err(e) => app.notify(e, true),
                }
            }
            if installed && ui.add(secondary(&with(ic::TRASH, "Remove from menu"))).clicked() {
                match crate::desktop::uninstall() {
                    Ok(()) => app.notify("Removed from your applications menu.", false),
                    Err(e) => app.notify(e, true),
                }
            }
        });

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(theme::bold("Taskbar").size(15.0));
            check_line(
                ui,
                Some(if pinned {
                    Ok("Pinned to the panel".into())
                } else {
                    Err("Not pinned yet".into())
                }),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let label = if pinned { "Pin again" } else { "Pin to taskbar" };
            if ui.add(secondary(&with(ic::PIN, label))).clicked() {
                match crate::desktop::pin_taskbar() {
                    Ok(msg) => app.notify(msg, false),
                    Err(e) => app.notify(e, true),
                }
            }
            if pinned && ui.add(secondary(&with(ic::PIN_OFF, "Unpin from taskbar"))).clicked() {
                match crate::desktop::unpin_taskbar() {
                    Ok(msg) => app.notify(msg, false),
                    Err(e) => app.notify(e, true),
                }
            }
        });
    });
}

/// Noir-style file/tool check: white check mark when found, subtle warning when missing.
/// The one way every feature reports a missing tool: what is missing, what that
/// breaks, and an Install button when the host package manager can provide it.
fn missing_dep(app: &mut App, ui: &mut egui::Ui, dep: crate::deps::Dep) {
    use crate::deps::Dep;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(ic::WARNING).color(theme::MUTED).size(15.0));
        ui.label(small(format!("{} is not installed, so {}.", dep.label(), dep.needed_for())));
    });
    ui.add_space(4.0);
    if crate::deps::in_flatpak() {
        let hint = if dep == Dep::MangoHud {
            "Install it with: flatpak install flathub org.freedesktop.Platform.VulkanLayer.MangoHud"
                .to_string()
        } else {
            format!("The Flatpak cannot install system tools. Install {} on your system.", dep.label())
        };
        ui.add(egui::Label::new(small(hint)).wrap());
        return;
    }
    let busy = app.dep_install.as_ref().map(|(d, _)| *d);
    if busy == Some(dep) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(small(format!("Installing {}… your system asks for your password.", dep.label())));
        });
    } else if dep.install_cmd(|c| crate::runner::which(c).is_some()).is_some() {
        let resp = ui.add_enabled(
            busy.is_none(),
            secondary(&with(ic::DOWNLOAD, &format!("Install {}", dep.label()))),
        );
        if resp.on_disabled_hover_text("Another install is running.").clicked() {
            app.install_dep(dep);
        }
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.label(small("Your distro has no package Igloo can install. Get it from"));
            ui.hyperlink(dep.homepage());
        });
    }
}

/// Download / update button for the OptiScaler release Igloo keeps in its data
/// folder. A custom path in Settings takes precedence over it.
fn optiscaler_download(app: &mut App, ui: &mut egui::Ui) {
    if app.opti_dl.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(small("Downloading OptiScaler (about 70 MB)…"));
        });
        return;
    }
    if crate::deps::seven_zip().is_none() {
        missing_dep(app, ui, crate::deps::Dep::SevenZip);
        return;
    }
    let ours = crate::paths::data_root().join("optiscaler");
    let label = match crate::optiscaler::installed_version(&ours) {
        Some(v) => format!("Update OptiScaler (have {v})"),
        None => "Download OptiScaler".to_string(),
    };
    if ui
        .add(secondary(&with(ic::DOWNLOAD, &label)))
        .on_hover_text("The latest release from github.com/optiscaler/OptiScaler (GPL-3.0).")
        .clicked()
    {
        app.download_optiscaler();
    }
}

fn check_line(ui: &mut egui::Ui, r: Option<Result<String, String>>) {
    let Some(r) = r else { return };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        match r {
            Ok(text) => {
                ui.label(RichText::new(ic::CHECK_CIRCLE).color(theme::WHITE).size(15.0));
                ui.label(small(text));
            }
            Err(text) => {
                ui.label(RichText::new(ic::WARNING).color(theme::MUTED).size(15.0));
                ui.label(small(text));
            }
        }
    });
}

fn proton_manager_card(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    card(ui, |ui| {
        section_title(ui, "Proton & Wine Manager");
        ui.label(small("Download and manage Proton-CachyOS, GE-Proton, Proton-EM, and Wine-GE directly into Steam's compatibilitytools.d."));
        ui.add_space(6.0);

        let dest = crate::proton_dl::install_dir();
        if crate::proton_dl::available() {
            check_line(
                ui,
                Some(Ok(format!(
                    "Install folder: {} (curl + tar ready)",
                    crate::paths::scrub(&dest.display().to_string())
                ))),
            );
        }
        for dep in [crate::deps::Dep::Curl, crate::deps::Dep::Tar] {
            if !dep.present() {
                missing_dep(app, ui, dep);
            }
        }
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for src in crate::proton_dl::Source::ALL {
                let active = app.proton_source == src;
                let b = egui::Button::new(
                    RichText::new(src.label())
                        .small()
                        .color(if active { theme::BLACK } else { theme::TEXT }),
                )
                .fill(if active { theme::WHITE } else { theme::RAISED })
                .stroke(if active {
                    Stroke::NONE
                } else {
                    Stroke::new(1.0, theme::LINE)
                })
                .min_size(Vec2::new(0.0, 30.0));
                if ui.add(b).clicked() {
                    if app.proton_source != src {
                        app.proton_source = src;
                        app.proton_releases.clear();
                        app.proton_error = None;
                    }
                    app.fetch_proton_releases(ctx);
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_fetch = !app.proton_fetching && crate::proton_dl::available();
                if ui
                    .add_enabled(can_fetch, primary(&with(ic::REFRESH, "Fetch releases")))
                    .clicked()
                {
                    app.fetch_proton_releases(ctx);
                }
                if app.proton_fetching {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(small("Fetching from GitHub…"));
                }
            });
        });
        ui.add_space(4.0);
        ui.label(small(app.proton_source.description()));

        if let Some(err) = &app.proton_error {
            ui.add_space(6.0);
            check_line(ui, Some(Err(err.clone())));
        }

        if let Some(tag) = &app.proton_installing {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new(format!("Downloading and extracting {tag}…")).color(theme::HEAD));
            });
        }

        if !app.proton_releases.is_empty() {
            ui.add_space(8.0);
            let releases = app.proton_releases.clone();
            let mut to_install: Option<crate::proton_dl::Release> = None;
            let mut to_remove: Option<crate::proton_dl::Release> = None;

            egui::Frame::new()
                .fill(theme::WELL)
                .stroke(Stroke::new(1.0, theme::CARD_LINE))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    // Tall enough to show several releases at once, never collapsing to a
                    // single row, and with the scrollbar always drawn so it is obvious the
                    // list continues below the fold.
                    const LIST_H: f32 = 340.0;
                    let inner_w = ui.available_width();
                    egui::ScrollArea::vertical()
                        .id_salt("proton_rel_list")
                        .auto_shrink([false, false])
                        .min_scrolled_height(LIST_H)
                        .max_height(LIST_H)
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(inner_w));
                            for (i, rel) in releases.iter().enumerate() {
                                let installed = crate::proton_dl::is_installed(rel, &dest);
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.label(theme::bold(&rel.tag).size(16.0));
                                        let size = if rel.size > 0 {
                                            crate::paths::human_bytes(rel.size)
                                        } else {
                                            "archive".into()
                                        };
                                        ui.label(small(format!("{} · {size}", rel.asset_name)));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if installed {
                                            if ui
                                                .add_enabled(
                                                    app.proton_installing.is_none(),
                                                    secondary(&with(ic::TRASH, "Remove")),
                                                )
                                                .clicked()
                                            {
                                                to_remove = Some(rel.clone());
                                            }
                                            ui.label(
                                                RichText::new(with(ic::CHECK_CIRCLE, "Installed"))
                                                    .small()
                                                    .color(theme::WHITE),
                                            );
                                        } else if ui
                                            .add_enabled(
                                                app.proton_installing.is_none(),
                                                primary(&with(ic::DOWNLOAD, "Install")),
                                            )
                                            .clicked()
                                        {
                                            to_install = Some(rel.clone());
                                        }
                                    });
                                });
                                ui.add_space(6.0);
                                if i + 1 < releases.len() {
                                    ui.separator();
                                }
                            }
                        });
                });

            if let Some(rel) = to_install {
                app.install_proton_release(rel, ctx);
            }
            if let Some(rel) = to_remove {
                app.remove_proton_release(&rel, ctx);
            }
        }
    });
}

fn modals(app: &mut App, ctx: &egui::Context) {
    let Some(modal) = app.modal.take() else {
        return;
    };
    let mut keep: Option<Modal> = None;
    match modal {
        Modal::AddManual {
            mut name,
            mut exe,
            mut native,
        } => {
            let mut open = true;
            egui::Window::new("Add game")
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label("Game name");
                    ui.text_edit_singleline(&mut name);
                    ui.add_space(6.0);
                    ui.label("Executable path");
                    ui.text_edit_singleline(&mut exe);
                    ui.add_space(6.0);
                    ui.checkbox(&mut native, "Native Linux executable");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let valid = !exe.trim().is_empty();
                        if ui
                            .add_enabled(valid, primary(&with(ic::PLUS, "Add game")))
                            .clicked()
                        {
                            let path = std::path::PathBuf::from(exe.trim());
                            let final_name = if name.trim().is_empty() {
                                path.file_stem()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "Game".into())
                            } else {
                                name.trim().to_string()
                            };
                            app.add_game(final_name, path, native);
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::AddManual { name, exe, native });
                        }
                    });
                });
            if !open {
                keep = None;
            }
        }
        Modal::Uninstall(id) => {
            let game = app.lib.get(&id).cloned();
            let title = game
                .as_ref()
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "this game".into());
            let dir = game.as_ref().map(crate::app::install_root);
            let epic = game
                .as_ref()
                .map(|g| g.source_key.starts_with("epic:"))
                .unwrap_or(false);
            let steam = game.as_ref().and_then(|g| g.steam_appid);
            let deletable = dir.as_deref().map(crate::app::safe_to_delete).unwrap_or(false);
            let mut open = true;
            egui::Window::new("Uninstall")
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(format!("Uninstall {title} and delete its game files?"));
                    ui.add_space(6.0);
                    if epic {
                        ui.label(
                            "legendary removes the install and its records. Your saved games and the library entry go with it.",
                        );
                    } else if steam.is_some() {
                        ui.label(
                            "Steam owns these files, so Steam opens and asks before deleting. Igloo then drops its library entry.",
                        );
                    } else if let Some(d) = &dir {
                        ui.label("This folder and everything in it will be deleted:");
                        ui.label(small(crate::paths::scrub(&d.display().to_string())));
                        if !deletable {
                            ui.add_space(4.0);
                            ui.label(
                                "Igloo will not delete that location. Open the folder and remove it by hand, then use Remove from library.",
                            );
                        }
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let can_go = epic || steam.is_some() || deletable;
                        if ui.add_enabled(can_go, primary("Uninstall")).clicked() {
                            app.uninstall_game(&id, &ctx);
                            keep = None;
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::Uninstall(id));
                        }
                    });
                });
            if !open {
                keep = None;
            }
        }
        Modal::Remove(id) => {
            let title = app
                .lib
                .get(&id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "this game".into());
            let mut open = true;
            egui::Window::new("Remove from library")
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Remove '{title}' from the library? Your game files on disk are not deleted."
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Remove")).clicked() {
                            if let Some(removed) = app.lib.get(&id).cloned() {
                                if !removed.source_key.is_empty()
                                    && !app.lib.ignored_sources.contains(&removed.source_key)
                                {
                                    app.lib.ignored_sources.push(removed.source_key);
                                }
                            }
                            app.lib.games.retain(|g| g.id != id);
                            app.lib.save();
                            if app.selected.as_deref() == Some(id.as_str()) {
                                app.selected = app.lib.games.first().map(|g| g.id.clone());
                            }
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::Remove(id));
                        }
                    });
                });
            if !open {
                keep = None;
            }
        }
        Modal::ResetPrefix(id) => {
            let pfx = app.lib.get(&id).map(|g| g.effective_prefix(&app.s));
            let mut open = true;
            egui::Window::new("Reset Wine prefix")
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label("Delete this game's Wine prefix so it is recreated cleanly on next Play?");
                    if let Some(p) = &pfx {
                        ui.label(small(crate::paths::scrub(&p.display().to_string())));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Delete prefix")).clicked() {
                            if let Some(p) = pfx {
                                let _ = std::fs::remove_dir_all(&p);
                                app.notify("Wine prefix deleted. It will be recreated on next Play.", false);
                            }
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::ResetPrefix(id));
                        }
                    });
                });
            if !open {
                keep = None;
            }
        }
        Modal::EpicInstall {
            app_name,
            title,
            mut base,
            mut prefix,
            mut platform,
        } => {
            let folder = app
                .epic_games
                .iter()
                .find(|g| g.app_name == app_name)
                .map(|g| {
                    if g.folder.is_empty() {
                        g.app_name.clone()
                    } else {
                        g.folder.clone()
                    }
                })
                .unwrap_or_else(|| app_name.clone());
            let mut open = true;
            let mut started = false;
            egui::Window::new(format!("Install {title}"))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .default_width(500.0)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.add(egui::Label::new(small(
                        "Epic downloads through legendary, with the login you already have. \
                         Nothing is purchased.",
                    )).wrap());
                    // Compatibility check before anything is spent: ProtonDB cannot
                    // answer without a Steam app id, but the anti-cheat database
                    // tracks Epic titles by name.
                    app.ensure_anticheat(ctx);
                    if let Some(st) = app
                        .anticheat
                        .as_ref()
                        .and_then(|db| db.lookup(&title))
                    {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("Anti-cheat: {}", st.label()))
                                .size(14.0)
                                .color(st.color()),
                        );
                    }
                    ui.add_space(10.0);
                    ui.label("Install to");
                    ui.horizontal(|ui| {
                        path_field(
                            ui,
                            egui::vec2(370.0, 32.0),
                            &mut base,
                            "",
                            true,
                            app.s.streamer_mode,
                        );
                        if ui.add(secondary(&with(ic::FOLDER, "Browse…"))).clicked() {
                            app.pick(
                                Target::EpicBase,
                                PickKind::Folder,
                                "Choose where Epic games are installed",
                                None,
                                Some(base.clone()),
                                ctx,
                            );
                        }
                    });
                    ui.label(small(crate::paths::scrub(&format!(
                        "Files land in {}/{}",
                        base.trim().trim_end_matches('/'),
                        folder
                    ))));
                    ui.add_space(10.0);
                    ui.label("Wine prefix");
                    ui.horizontal(|ui| {
                        path_field(
                            ui,
                            egui::vec2(370.0, 32.0),
                            &mut prefix,
                            "",
                            true,
                            app.s.streamer_mode,
                        );
                        if ui.add(secondary(&with(ic::FOLDER, "Browse…"))).clicked() {
                            app.pick(
                                Target::EpicPrefix,
                                PickKind::Folder,
                                "Choose the Wine prefix for this game",
                                None,
                                Some(prefix.clone()),
                                ctx,
                            );
                        }
                    });
                    ui.label(small(
                        "Created on first launch. Point it at an existing prefix to keep saves together.",
                    ));
                    let has_linux = app
                        .epic_games
                        .iter()
                        .find(|g| g.app_name == app_name)
                        .is_some_and(|g| g.linux);
                    if has_linux {
                        ui.add_space(12.0);
                        ui.label("Build");
                        ui.horizontal(|ui| {
                            for choice in ["Linux", "Windows"] {
                                let picked = platform.eq_ignore_ascii_case(choice);
                                let label = if choice == "Linux" {
                                    with(ic::PLAY, "Linux (native)")
                                } else {
                                    with(ic::GRID_FOUR, "Windows (Proton)")
                                };
                                let btn = if picked {
                                    theme::primary(&label)
                                } else {
                                    theme::secondary(&label)
                                };
                                if ui
                                    .add(btn)
                                    .on_hover_text(if choice == "Linux" {
                                        "Epic ships a Linux build of this game."
                                    } else {
                                        "Download the Windows build and run it with Proton."
                                    })
                                    .clicked()
                                {
                                    platform = choice.to_string();
                                }
                            }
                        });
                        ui.label(small(
                            "This game has a Linux port. Pick Windows if the port misbehaves, and it will run through Proton instead.",
                        ));
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let valid = !base.trim().is_empty();
                        if ui
                            .add_enabled(valid, primary(&with(ic::DOWNLOAD, "Start download")))
                            .clicked()
                        {
                            app.epic_install_with(
                                &app_name,
                                base.trim(),
                                prefix.trim(),
                                &platform,
                                ctx,
                            );
                            started = true;
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::EpicInstall {
                                app_name: app_name.clone(),
                                title: title.clone(),
                                base: base.clone(),
                                prefix: prefix.clone(),
                                platform: platform.clone(),
                            });
                        }
                    });
                });
            if !open || started {
                keep = None;
            }
        }
        Modal::EpicMove {
            app_name,
            title,
            mut base,
        } => {
            let current = app
                .epic_installed
                .iter()
                .find(|i| i.app_name == app_name)
                .map(|i| (i.path.clone(), i.size));
            let mut open = true;
            let mut moved = false;
            egui::Window::new(format!("Move {title}"))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .default_width(500.0)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.add(egui::Label::new(small(
                        "legendary moves the game's files itself and updates its own records, \
                         so nothing has to be reinstalled. Your library entry follows.",
                    )).wrap());
                    if let Some((path, size)) = &current {
                        ui.add_space(6.0);
                        ui.label(small(format!(
                            "Now {} · {}",
                            crate::paths::scrub(&path.display().to_string()),
                            crate::paths::human_bytes(*size)
                        )));
                    }
                    ui.add_space(10.0);
                    ui.label("Move to");
                    ui.horizontal(|ui| {
                        path_field(
                            ui,
                            egui::vec2(370.0, 32.0),
                            &mut base,
                            "",
                            true,
                            app.s.streamer_mode,
                        );
                        if ui.add(secondary(&with(ic::FOLDER, "Browse…"))).clicked() {
                            app.pick(
                                Target::EpicMoveBase,
                                PickKind::Folder,
                                "Choose the drive or folder to move this game to",
                                None,
                                Some(base.clone()),
                                ctx,
                            );
                        }
                    });
                    ui.label(small(
                        "Pick the root of the other drive, e.g. /mnt/games/epic. The game's own \
                         folder is created inside it.",
                    ));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let valid = !base.trim().is_empty();
                        if ui
                            .add_enabled(valid, primary(&with(ic::DISK, "Move game")))
                            .clicked()
                        {
                            app.epic_move_with(&app_name, base.trim(), ctx);
                            moved = true;
                        } else if ui.add(secondary("Cancel")).clicked() {
                            // close
                        } else {
                            keep = Some(Modal::EpicMove {
                                app_name: app_name.clone(),
                                title: title.clone(),
                                base: base.clone(),
                            });
                        }
                    });
                });
            if !open || moved {
                keep = None;
            }
        }
    }
    app.modal = keep;
}
