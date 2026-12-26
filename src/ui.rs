// SPDX-License-Identifier: GPL-3.0-or-later
use crate::apps::{APP_ID, Item, Kind, Paths, collect};
use crate::gpu::{self, Gpus, Mode, Recipes, SearchDirs, flatpak_nvidia_ext};
use crate::i18n::tr;
use crate::intro;
use crate::status::{dgpu_users, faugus_running};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Short labels that fit the row: "Power saving · Intel", "High performance · NVIDIA".
fn labels(igpu: &gpu::Gpu, dgpu: &gpu::Gpu) -> [String; 3] {
    [
        tr("Automatic").to_string(),
        format!("{} · {}", tr("Power saving"), igpu.vendor_name()),
        format!("{} · {}", tr("High performance"), dgpu.vendor_name()),
    ]
}

fn icon_for(name: Option<&str>) -> gtk::Image {
    let img = gtk::Image::builder().pixel_size(32).build();
    match name {
        Some(n) if n.starts_with('/') => {
            img.set_from_gicon(&gio::FileIcon::new(&gio::File::for_path(n)))
        }
        Some(n) if !n.is_empty() => img.set_icon_name(Some(n)),
        _ => img.set_icon_name(Some("application-x-executable")),
    }
    img
}

/// AdwComboRow's own factories cut the text at 20 characters ("High performance · NV…"); these
/// always show it whole. `check_for` adds the tick that marks the current choice in the popup.
fn label_factory(check_for: Option<&adw::ComboRow>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let combo = check_for.map(|c| c.downgrade());
    factory.connect_setup(move |_, obj| {
        let li = obj.downcast_ref::<gtk::ListItem>().expect("a ListItem");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let label = gtk::Label::builder().xalign(0.0).build();
        li.property_expression("item")
            .chain_property::<gtk::StringObject>("string")
            .bind(&label, "label", gtk::Widget::NONE);
        content.append(&label);
        if let Some(combo) = combo.as_ref().and_then(|c| c.upgrade()) {
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            content.append(&check);
            let update = {
                let (combo, li) = (combo.downgrade(), li.downgrade());
                move || {
                    if let (Some(combo), Some(li)) = (combo.upgrade(), li.upgrade()) {
                        let on = combo.selected() == li.position();
                        check.set_opacity(if on { 1.0 } else { 0.0 });
                    }
                }
            };
            let u = update.clone();
            li.connect_position_notify(move |_| u());
            combo.connect_selected_notify(move |_| update());
        }
        li.set_child(Some(&content));
    });
    factory
}

struct Row {
    row: adw::ComboRow,
    item: RefCell<Item>,
    busy: Cell<bool>,
}

struct State {
    paths: Paths,
    recipes: Recipes,
    rows: RefCell<Vec<Rc<Row>>>,
    labels: [String; 3],
    toasts: adw::ToastOverlay,
    search: gtk::SearchEntry,
    only_custom: gtk::ToggleButton,
}

impl State {
    fn subtitle(&self, item: &Item) -> String {
        match &item.kind {
            Kind::Native { prefers_dgpu, .. } => {
                let mut s = tr("Native").to_string();
                if *prefers_dgpu {
                    s += tr(" · requests the dedicated GPU by default");
                }
                s
            }
            Kind::Flatpak { .. } => {
                let mut s = tr("Flatpak").to_string();
                if self.recipes.dgpu.nvidia_proprietary()
                    && let Some((ext, false)) = flatpak_nvidia_ext()
                {
                    s += &tr(" · install {ext} to use the dedicated GPU").replace("{ext}", &ext);
                }
                s
            }
            Kind::Game { .. } => tr("Faugus game").to_string(),
        }
    }

    fn toast(&self, msg: &str) {
        let t = adw::Toast::new(&glib::markup_escape_text(msg));
        t.set_timeout(4);
        self.toasts.add_toast(t);
    }

    fn refilter(&self) {
        let q = self.search.text().to_lowercase();
        let only = self.only_custom.is_active();
        for r in self.rows.borrow().iter() {
            let name = r.item.borrow().name.to_lowercase();
            r.row
                .set_visible(name.contains(&q) && (!only || r.row.selected() != Mode::Auto as u32));
        }
    }

    fn on_changed(&self, r: &Row) {
        if r.busy.get() {
            return;
        }
        let mode = Mode::from_index(r.row.selected());
        let mut item = r.item.borrow_mut();
        let res = item.apply(mode, &self.recipes, &self.paths).and_then(|_| {
            if item.current(&self.paths) == mode {
                Ok(())
            } else {
                Err(tr("the change was not saved").to_string())
            }
        });
        let msg = match res {
            Ok(()) => {
                let mut msg = tr("{name}: {mode}. Restart it to apply.")
                    .replace("{name}", &item.name)
                    .replace("{mode}", &self.labels[mode as usize]);
                if matches!(item.kind, Kind::Flatpak { .. })
                    && mode == Mode::Dedicated
                    && self.recipes.dgpu.nvidia_proprietary()
                    && let Some((ext, false)) = flatpak_nvidia_ext()
                {
                    msg = tr("{name}: Flatpak needs {ext} to use the dedicated GPU")
                        .replace("{name}", &item.name)
                        .replace("{ext}", &ext);
                }
                if matches!(item.kind, Kind::Game { .. }) && faugus_running() {
                    msg = tr("Close Faugus Launcher first: it may overwrite this change.")
                        .to_string();
                }
                msg
            }
            Err(e) => {
                r.busy.set(true);
                r.row.set_selected(item.current(&self.paths) as u32);
                r.busy.set(false);
                tr("Could not change {name}: {err}")
                    .replace("{name}", &item.name)
                    .replace("{err}", &e)
            }
        };
        drop(item);
        self.toast(&msg);
        self.refilter();
    }
}

fn status_group(
    dgpu: &gpu::Gpu,
    igpu: &gpu::Gpu,
    window: &adw::ApplicationWindow,
) -> adw::PreferencesGroup {
    let grp = adw::PreferencesGroup::builder()
        .title(tr("Dedicated GPU"))
        .description(glib::markup_escape_text(&format!(
            "{}  +  {}",
            igpu.title(),
            dgpu.title()
        )))
        .build();
    let row = adw::ActionRow::new();
    let icon = gtk::Image::builder().pixel_size(24).build();
    row.add_prefix(&icon);
    grp.add(&row);
    let update = {
        let dgpu = dgpu.clone();
        move |row: &adw::ActionRow, icon: &gtk::Image| {
            let st = dgpu.runtime_status();
            if st == "suspended" {
                icon.set_icon_name(Some("weather-clear-night-symbolic"));
                row.set_title(tr("Suspended (off)"));
            } else {
                icon.set_icon_name(Some("power-profile-performance-symbolic"));
                row.set_title(&glib::markup_escape_text(if st == "active" {
                    tr("Active")
                } else {
                    &st
                }));
            }
            let users = dgpu_users(&dgpu);
            let sub = if users.is_empty() {
                tr("No app is using it").to_string()
            } else {
                format!(
                    "{}{}",
                    tr("Used by: "),
                    users.into_iter().collect::<Vec<_>>().join(", ")
                )
            };
            row.set_subtitle(&glib::markup_escape_text(&sub));
        }
    };
    update(&row, &icon);
    let (wr, wi, ww) = (row.downgrade(), icon.downgrade(), window.downgrade());
    glib::timeout_add_seconds_local(5, move || {
        let (Some(row), Some(icon), Some(win)) = (wr.upgrade(), wi.upgrade(), ww.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        if win.is_visible() && !win.is_suspended() {
            update(&row, &icon);
        }
        glib::ControlFlow::Continue
    });
    grp
}

fn build_window(app: &adw::Application) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("GPU Picker")
        .default_width(720)
        .default_height(820)
        .build();
    let toasts = adw::ToastOverlay::new();
    let header = adw::HeaderBar::new();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&toasts));
    let overlay = gtk::Overlay::builder().child(&tv).build();
    window.set_content(Some(&overlay));

    let gpus: Gpus = gpu::detect(&gpu::default_sysfs());
    let (Some(igpu), Some(dgpu)) = (gpus.integrated.clone(), gpus.dedicated.clone()) else {
        let found: Vec<String> = gpus.all.iter().map(gpu::Gpu::title).collect();
        let found = if found.is_empty() {
            tr("none").to_string()
        } else {
            found.join(", ")
        };
        toasts.set_child(Some(
            &adw::StatusPage::builder()
                .icon_name("video-display-symbolic")
                .title(tr("No hybrid graphics detected"))
                .description(glib::markup_escape_text(
                    &tr("This tool needs two GPUs (integrated + dedicated). Found: {gpus}")
                        .replace("{gpus}", &found),
                ))
                .build(),
        ));
        return window;
    };

    intro::play(
        &overlay,
        [&igpu, &dgpu].map(|g| g.vendor_name().to_string()),
    );

    let search = gtk::SearchEntry::builder()
        .hexpand(true)
        .placeholder_text(tr("Search apps and games…"))
        .build();
    header.set_title_widget(Some(&search));
    let only_custom = gtk::ToggleButton::builder()
        .icon_name("checkbox-checked-symbolic")
        .tooltip_text(tr("Show only apps with a setting"))
        .build();
    header.pack_end(&only_custom);

    let paths = Paths::from_env();
    let state = Rc::new(State {
        recipes: Recipes::new(igpu.clone(), dgpu.clone(), &SearchDirs::from_env()),
        paths,
        rows: RefCell::new(vec![]),
        labels: labels(&igpu, &dgpu),
        toasts: toasts.clone(),
        search: search.clone(),
        only_custom: only_custom.clone(),
    });

    let page = adw::PreferencesPage::new();
    page.add(&status_group(&dgpu, &igpu, &window));
    page.add(&adw::PreferencesGroup::builder().description(tr(
        "Automatic = whatever the system decides (usually the integrated GPU). Changes apply the next time the app starts: close it completely first.",
    )).build());

    let (games, apps) = collect(&state.paths);
    let model = gtk::StringList::new(&state.labels.iter().map(String::as_str).collect::<Vec<_>>());
    let factory = label_factory(None);
    let add_rows = |title: &str, items: Vec<Item>| {
        if items.is_empty() {
            return;
        }
        let grp = adw::PreferencesGroup::builder().title(title).build();
        for item in items {
            let row = adw::ComboRow::builder()
                .title(glib::markup_escape_text(&item.name))
                .subtitle(glib::markup_escape_text(&state.subtitle(&item)))
                .model(&model)
                .factory(&factory)
                .build();
            row.set_list_factory(Some(&label_factory(Some(&row))));
            row.add_prefix(&icon_for(item.icon.as_deref()));
            row.set_selected(item.current(&state.paths) as u32);
            let r = Rc::new(Row {
                row: row.clone(),
                item: RefCell::new(item),
                busy: Cell::new(false),
            });
            let (st, rr) = (Rc::downgrade(&state), Rc::downgrade(&r));
            row.connect_selected_notify(move |_| {
                if let (Some(st), Some(rr)) = (st.upgrade(), rr.upgrade()) {
                    st.on_changed(&rr);
                }
            });
            state.rows.borrow_mut().push(r);
            grp.add(&row);
        }
        page.add(&grp);
    };
    add_rows(tr("Games (Faugus Launcher)"), games);
    add_rows(tr("Applications"), apps);
    toasts.set_child(Some(&page));

    let st = Rc::downgrade(&state);
    search.connect_search_changed(move |_| {
        if let Some(st) = st.upgrade() {
            st.refilter();
        }
    });
    let st = Rc::downgrade(&state);
    only_custom.connect_toggled(move |_| {
        if let Some(st) = st.upgrade() {
            st.refilter();
        }
    });
    // keep the state alive as long as the window
    let keep = RefCell::new(Some(state));
    window.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
    window
}

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        let win = app
            .active_window()
            .unwrap_or_else(|| build_window(app).upcast());
        win.present();
        // Dev/docs helper: render the window to a PNG and quit (screenshots for the README).
        if let Some(path) = std::env::var_os("GPU_PICKER_SCREENSHOT") {
            let app = app.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                let (w, h) = (win.width(), win.height());
                let snap = gtk::Snapshot::new();
                gtk::WidgetPaintable::new(Some(&win)).snapshot(&snap, w as f64, h as f64);
                if let (Some(node), Some(r)) = (snap.to_node(), win.renderer()) {
                    let _ = r.render_texture(&node, None).save_to_png(&path);
                }
                app.quit();
            });
        }
    });
    app.run_with_args::<&str>(&[])
}
