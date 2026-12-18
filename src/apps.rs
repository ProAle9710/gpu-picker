// SPDX-License-Identifier: GPL-3.0-or-later
//! Apps and games, their current GPU mode, and how a mode is written to disk.
//!
//! Everything lives in the user's home, never in /usr:
//!  * native apps: a copy of the .desktop file in $XDG_DATA_HOME/applications whose Exec lines are
//!    prefixed with `/usr/bin/env VAR=...` (+ the D-Bus .service file for DBusActivatable apps);
//!  * Flatpak apps: [Environment] in $XDG_DATA_HOME/flatpak/overrides/<app-id>;
//!  * Faugus Launcher games: `launch_arguments` in faugus-launcher/games.json.
//!
//! .desktop files are read directly following the XDG desktop-entry spec, so behaviour doesn't
//! depend on the GLib version (GDesktopAppInfo moved to GioUnix in GLib 2.86).

use crate::exec::{args_env, build_args, build_exec, env_map};
use crate::gpu::{Mode, Recipes, is_gpu_var, mode_from_env};
use gtk::glib::{self, KeyFile, KeyFileFlags};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const APP_ID: &str = "io.github.proale9710.GpuPicker";
/// Marks files created by us: they are deleted again when the app goes back to "Automatic".
pub const MARK: &str = "X-GpuPicker-Copy";
const DE: &str = "Desktop Entry";
const DBUS: &str = "D-BUS Service";

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty() && Path::new(v).is_absolute())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(default))
}

pub fn user_data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
    pub user_data: PathBuf,
    pub user_config: PathBuf,
    pub system_data: Vec<PathBuf>,
    /// Ask the session bus to re-read service files after editing one.
    pub reload_dbus: bool,
}

impl Paths {
    pub fn from_env() -> Paths {
        let sys = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        Paths {
            home: home(),
            user_data: user_data_dir(),
            user_config: xdg("XDG_CONFIG_HOME", ".config"),
            system_data: sys
                .split(':')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect(),
            reload_dbus: true,
        }
    }

    fn local_apps(&self) -> PathBuf {
        self.user_data.join("applications")
    }
    fn local_dbus(&self) -> PathBuf {
        self.user_data.join("dbus-1/services")
    }
    fn flatpak_overrides(&self) -> PathBuf {
        self.user_data.join("flatpak/overrides")
    }
}

// ------------------------------------------------------------------ key files

fn load(path: &Path) -> Result<KeyFile, glib::Error> {
    let kf = KeyFile::new();
    kf.load_from_file(
        path,
        KeyFileFlags::KEEP_COMMENTS | KeyFileFlags::KEEP_TRANSLATIONS,
    )?;
    Ok(kf)
}

fn get(kf: &KeyFile, group: &str, key: &str) -> Option<String> {
    kf.string(group, key).ok().map(|s| s.to_string())
}

fn get_bool(kf: &KeyFile, group: &str, key: &str) -> bool {
    kf.boolean(group, key).unwrap_or(false)
}

fn has(kf: &KeyFile, group: &str, key: &str) -> bool {
    kf.has_key(group, key).unwrap_or(false)
}

fn save(kf: &KeyFile, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    kf.save_to_file(path).map_err(|e| e.to_string())
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------------ desktop entries

struct Entry {
    /// Highest-priority file for this desktop id (may be the user's own copy).
    path: PathBuf,
    /// First copy found in the system data dirs, if any.
    system: Option<PathBuf>,
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if p.is_dir() {
            walk(&p, &format!("{prefix}{name}-"), out);
        } else if name.ends_with(".desktop") {
            out.push((format!("{prefix}{name}"), p));
        }
    }
}

fn scan(paths: &Paths) -> BTreeMap<String, Entry> {
    let mut map: BTreeMap<String, Entry> = BTreeMap::new();
    let mut files = vec![];
    walk(&paths.local_apps(), "", &mut files);
    for (id, p) in files {
        map.insert(
            id,
            Entry {
                path: p,
                system: None,
            },
        );
    }
    for dir in &paths.system_data {
        let mut files = vec![];
        walk(&dir.join("applications"), "", &mut files);
        for (id, p) in files {
            let e = map.entry(id).or_insert_with(|| Entry {
                path: p.clone(),
                system: None,
            });
            if e.system.is_none() {
                e.system = Some(p);
            }
        }
    }
    map
}

fn in_path(prog: &str) -> bool {
    if prog.contains('/') {
        return Path::new(prog).is_file();
    }
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
        .unwrap_or(false)
}

/// First argument of an Exec value, honouring the spec's double-quote rules.
fn exec_program(exec: &str) -> String {
    let exec = exec.trim_start();
    let Some(rest) = exec.strip_prefix('"') else {
        return exec.split_whitespace().next().unwrap_or("").to_string();
    };
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Same rules a desktop shell uses to decide whether to list an entry.
fn should_show(kf: &KeyFile) -> bool {
    if get(kf, DE, "Type").as_deref() != Some("Application")
        || get_bool(kf, DE, "NoDisplay")
        || get_bool(kf, DE, "Hidden")
    {
        return false;
    }
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let list = |key| -> Vec<String> {
        get(kf, DE, key)
            .map(|v| {
                v.split(';')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let only = list("OnlyShowIn");
    if !only.is_empty() && !only.iter().any(|d| desktops.contains(d)) {
        return false;
    }
    if list("NotShowIn").iter().any(|d| desktops.contains(d)) {
        return false;
    }
    if let Some(t) = get(kf, DE, "TryExec")
        && !in_path(&t)
    {
        return false;
    }
    if !get_bool(kf, DE, "DBusActivatable") {
        let Some(exec) = get(kf, DE, "Exec") else {
            return false;
        };
        let prog = exec_program(&exec);
        if prog.is_empty() || !in_path(&prog) {
            return false;
        }
    }
    true
}

// ------------------------------------------------------------------ items

#[derive(Clone, Debug)]
pub enum Kind {
    Native {
        file: PathBuf,
        system: Option<PathBuf>,
        dbus: bool,
        prefers_dgpu: bool,
    },
    Flatpak {
        app_id: String,
    },
    Game {
        games_file: PathBuf,
        game_id: String,
        args: String,
    },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub kind: Kind,
}

impl Item {
    pub fn current(&self, paths: &Paths) -> Mode {
        match &self.kind {
            Kind::Native { file, dbus, .. } => {
                let local = paths.local_apps().join(&self.id);
                let f = if local.is_file() { local } else { file.clone() };
                let exec = load(&f)
                    .ok()
                    .and_then(|kf| get(&kf, DE, "Exec"))
                    .unwrap_or_default();
                let mut mode = mode_from_env(&env_map(&exec));
                let svc = paths
                    .local_dbus()
                    .join(format!("{}.service", self.bus_name()));
                if mode == Mode::Auto && *dbus && svc.is_file() {
                    let exec = load(&svc)
                        .ok()
                        .and_then(|kf| get(&kf, DBUS, "Exec"))
                        .unwrap_or_default();
                    mode = mode_from_env(&env_map(&exec));
                }
                mode
            }
            Kind::Flatpak { app_id } => {
                let mut env = HashMap::new();
                if let Ok(kf) = load(&paths.flatpak_overrides().join(app_id))
                    && let Ok(keys) = kf.keys("Environment")
                {
                    for k in keys.iter() {
                        if let Some(v) = get(&kf, "Environment", k.as_str()) {
                            env.insert(k.to_string(), v);
                        }
                    }
                }
                mode_from_env(&env)
            }
            Kind::Game { args, .. } => mode_from_env(&args_env(args)),
        }
    }

    fn bus_name(&self) -> &str {
        self.id.strip_suffix(".desktop").unwrap_or(&self.id)
    }

    pub fn apply(&mut self, mode: Mode, r: &Recipes, paths: &Paths) -> Result<(), String> {
        match &mut self.kind {
            Kind::Native {
                file, system, dbus, ..
            } => {
                let local = paths.local_apps().join(&self.id);
                let env = r.native(mode);
                let (kf, ours) = if local.is_file() {
                    let kf = load(&local).map_err(|e| e.to_string())?;
                    let ours = has(&kf, DE, MARK);
                    (kf, ours)
                } else {
                    (
                        load(system.as_deref().unwrap_or(file)).map_err(|e| e.to_string())?,
                        true,
                    )
                };
                if mode == Mode::Auto && ours && system.is_some() {
                    remove_if_exists(&local)?;
                } else {
                    for g in kf.groups().iter() {
                        if let Some(ex) = get(&kf, g.as_str(), "Exec") {
                            kf.set_string(g.as_str(), "Exec", &build_exec(&ex, &env));
                        }
                    }
                    let src = system.as_deref().and_then(|p| load(p).ok());
                    for key in ["PrefersNonDefaultGPU", "X-KDE-RunOnDiscreteGpu"] {
                        if mode == Mode::Auto {
                            // back to whatever the system file says
                            match src.as_ref().and_then(|s| get(s, DE, key)) {
                                Some(v) => kf.set_string(DE, key, &v),
                                None => {
                                    let _ = kf.remove_key(DE, key);
                                }
                            }
                        } else {
                            // GNOME / KDE launch hints, kept consistent with the env
                            kf.set_boolean(DE, key, mode == Mode::Dedicated);
                        }
                    }
                    if ours {
                        kf.set_boolean(DE, MARK, true);
                    }
                    save(&kf, &local)?;
                }
                if *dbus {
                    let bus = self
                        .id
                        .strip_suffix(".desktop")
                        .unwrap_or(&self.id)
                        .to_string();
                    apply_dbus(&bus, &env, mode, paths)?;
                }
                let _ = std::process::Command::new("update-desktop-database")
                    .arg(paths.local_apps())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                Ok(())
            }
            Kind::Flatpak { app_id } => {
                let path = paths.flatpak_overrides().join(app_id.as_str());
                let kf = if path.is_file() {
                    load(&path).map_err(|e| e.to_string())?
                } else {
                    KeyFile::new()
                };
                if let Ok(keys) = kf.keys("Environment") {
                    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
                    for k in keys.iter().filter(|k| is_gpu_var(k)) {
                        let _ = kf.remove_key("Environment", k);
                    }
                }
                for (k, v) in r.flatpak(mode) {
                    kf.set_string("Environment", &k, &v);
                }
                if kf
                    .keys("Environment")
                    .map(|k| k.is_empty())
                    .unwrap_or(false)
                {
                    let _ = kf.remove_group("Environment");
                }
                if kf.groups().is_empty() {
                    remove_if_exists(&path)
                } else {
                    save(&kf, &path)
                }
            }
            Kind::Game {
                games_file,
                game_id,
                args,
            } => {
                let text = fs::read_to_string(&games_file).map_err(|e| e.to_string())?;
                let mut games: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                let list = games.as_array_mut().ok_or("games.json is not a list")?;
                for g in list.iter_mut() {
                    if g.get("gameid").and_then(Value::as_str) == Some(game_id.as_str()) {
                        let old = g
                            .get("launch_arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let new = build_args(old, &r.native(mode));
                        g["launch_arguments"] = Value::String(new.clone());
                        // Faugus >= 2.6 applies its own per-game GPU after our args and warms the dGPU
                        if g.get("gpu").is_some() {
                            g["gpu"] = Value::String(String::new());
                        }
                        *args = new;
                    }
                }
                write_json(games_file, &games)
            }
        }
    }
}

fn apply_dbus(bus: &str, env: &crate::gpu::Env, mode: Mode, paths: &Paths) -> Result<(), String> {
    let name = format!("{bus}.service");
    let local = paths.local_dbus().join(&name);
    let src = paths
        .system_data
        .iter()
        .map(|d| d.join("dbus-1/services").join(&name))
        .find(|p| p.is_file());
    let (kf, ours) = if local.is_file() {
        let kf = load(&local).map_err(|e| e.to_string())?;
        // a comment, not a key: dbus-daemon / dbus-broker only expect known keys
        let ours = kf
            .comment(Some(DBUS), None)
            .map(|c| c.contains(MARK))
            .unwrap_or(false);
        (kf, ours)
    } else if let Some(s) = &src {
        (load(s).map_err(|e| e.to_string())?, true)
    } else {
        return Ok(());
    };
    if mode == Mode::Auto && ours && src.is_some() {
        remove_if_exists(&local)?;
    } else if let Some(ex) = get(&kf, DBUS, "Exec") {
        kf.set_string(DBUS, "Exec", &build_exec(&ex, env));
        if ours {
            kf.set_comment(Some(DBUS), None, &format!(" {MARK}"))
                .map_err(|e| e.to_string())?;
        }
        save(&kf, &local)?;
    }
    if paths.reload_dbus {
        reload_dbus();
    }
    Ok(())
}

fn reload_dbus() {
    use gtk::gio;
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) {
        let _ = bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReloadConfig",
            None,
            None,
            gio::DBusCallFlags::NONE,
            2000,
            None::<&gio::Cancellable>,
        );
    }
}

/// Faugus writes games.json with 4-space indentation; keep it that way. Atomic replace.
fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    serde::Serialize::serialize(v, &mut ser).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(&buf).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn faugus_games_file(paths: &Paths) -> Option<PathBuf> {
    let fl = paths.home.join(".var/app/io.github.Faugus.faugus-launcher");
    [
        paths.user_data.join("faugus-launcher/games.json"),
        paths.user_config.join("faugus-launcher/games.json"),
        fl.join("data/faugus-launcher/games.json"),
        fl.join("config/faugus-launcher/games.json"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn faugus_game_id(exec: &str) -> Option<String> {
    if !exec.contains("faugus") {
        return None;
    }
    let toks: Vec<&str> = exec.split_whitespace().collect();
    toks.iter()
        .position(|t| *t == "--game")
        .and_then(|i| toks.get(i + 1))
        .map(|s| s.to_string())
}

/// -> (games, apps), both sorted by name.
pub fn collect(paths: &Paths) -> (Vec<Item>, Vec<Item>) {
    let mut apps = vec![];
    let mut faugus_icons: HashMap<String, String> = HashMap::new();
    for (id, e) in scan(paths) {
        if id == format!("{APP_ID}.desktop") {
            continue;
        }
        let Ok(kf) = load(&e.path) else { continue };
        if !should_show(&kf) {
            continue;
        }
        let exec = get(&kf, DE, "Exec").unwrap_or_default();
        let icon = get(&kf, DE, "Icon");
        if let Some(game) = faugus_game_id(&exec) {
            if let Some(i) = icon {
                faugus_icons.insert(game, i);
            }
            continue;
        }
        let name = kf
            .locale_string(DE, "Name", None)
            .map(|s| s.to_string())
            .unwrap_or_else(|_| id.clone());
        let kind = match get(&kf, DE, "X-Flatpak") {
            Some(app_id) => Kind::Flatpak { app_id },
            None => Kind::Native {
                file: e.path.clone(),
                system: e.system.clone(),
                dbus: get_bool(&kf, DE, "DBusActivatable"),
                prefers_dgpu: get_bool(&kf, DE, "PrefersNonDefaultGPU"),
            },
        };
        apps.push(Item {
            id,
            name,
            icon,
            kind,
        });
    }
    let mut games = vec![];
    if let Some(gf) = faugus_games_file(paths) {
        let data: Value = fs::read_to_string(&gf)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let icons_dir = gf.parent().unwrap_or(Path::new("/")).join("icons");
        for g in data.as_array().into_iter().flatten() {
            let Some(gid) = g.get("gameid").and_then(Value::as_str) else {
                continue;
            };
            let png = icons_dir.join(format!("{gid}.png"));
            let icon = faugus_icons
                .get(gid)
                .cloned()
                .or_else(|| png.is_file().then(|| png.to_string_lossy().into_owned()));
            games.push(Item {
                id: format!("faugus:{gid}"),
                name: g
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(gid)
                    .to_string(),
                icon,
                kind: Kind::Game {
                    games_file: gf.clone(),
                    game_id: gid.to_string(),
                    args: g
                        .get("launch_arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                },
            });
        }
    }
    let key = |i: &Item| i.name.to_lowercase();
    apps.sort_by_key(key);
    games.sort_by_key(key);
    (games, apps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::tests::{make_share, make_sysfs};
    use crate::gpu::{Recipes, detect};

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    struct Fixture {
        _t: tempfile::TempDir,
        paths: Paths,
        recipes: Recipes,
    }

    fn fixture() -> Fixture {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let gpus = detect(&make_sysfs(&root.join("hw"), "intel+nvidia"));
        let recipes = Recipes::new(
            gpus.integrated.unwrap(),
            gpus.dedicated.unwrap(),
            &make_share(root),
        );
        let sys = root.join("sys");
        let apps = sys.join("applications");
        let de = |name: &str, body: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nName[es]={name} ES\n{body}")
        };
        write(
            &apps.join("org.example.Plain.desktop"),
            &(de("Plain", "Exec=true plain %U\nActions=new;\n")
                + "\n[Desktop Action new]\nName=New\nExec=true plain --new\n"),
        );
        write(
            &apps.join("org.example.Dbus.desktop"),
            &de("Dbus", "Exec=true dbusapp\nDBusActivatable=true\n"),
        );
        write(
            &apps.join("org.example.Flat.desktop"),
            &de(
                "Flat",
                "Exec=true run org.example.Flat\nX-Flatpak=org.example.Flat\n",
            ),
        );
        write(
            &apps.join("faugus-g.desktop"),
            &de(
                "G",
                "Exec=true faugus-launcher --game mygame\nIcon=/x/g.png\n",
            ),
        );
        write(&apps.join("kde/sub.desktop"), &de("Sub", "Exec=true sub\n"));
        write(
            &apps.join("quoted.desktop"),
            &de("Quoted", "Exec=\"/usr/bin/env\" --version\n"),
        );
        write(
            &apps.join("hidden.desktop"),
            &de("Hidden", "Exec=true\nNoDisplay=true\n"),
        );
        write(
            &apps.join("missing.desktop"),
            &de("Missing", "Exec=/nonexistent/bin/app\n"),
        );
        write(
            &apps.join(format!("{APP_ID}.desktop")),
            &de("Self", "Exec=true\n"),
        );
        write(
            &sys.join("dbus-1/services/org.example.Dbus.service"),
            "[D-BUS Service]\nName=org.example.Dbus\nExec=/usr/bin/dbusapp --gapplication-service\n",
        );
        let home = root.join("home");
        write(
            &home.join(".local/share/faugus-launcher/games.json"),
            r#"[{"gameid": "mygame", "title": "My Game", "launch_arguments": "PROTON_LOG=1", "gpu": "0000:01:00.0", "extra": [1, "ñ"]}]"#,
        );
        let paths = Paths {
            home: home.clone(),
            user_data: home.join(".local/share"),
            user_config: home.join(".config"),
            system_data: vec![sys],
            reload_dbus: false,
        };
        Fixture {
            _t: t,
            paths,
            recipes,
        }
    }

    #[test]
    fn collects_and_filters() {
        let f = fixture();
        let (games, apps) = collect(&f.paths);
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "org.example.Dbus.desktop",
                "org.example.Flat.desktop",
                "org.example.Plain.desktop",
                "quoted.desktop",
                "kde-sub.desktop"
            ]
        );
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "My Game");
        assert_eq!(games[0].icon.as_deref(), Some("/x/g.png"));
    }

    #[test]
    fn apply_cycle_every_kind() {
        let f = fixture();
        let (mut games, mut apps) = collect(&f.paths);
        for it in apps.iter_mut().chain(games.iter_mut()) {
            for mode in [
                Mode::Integrated,
                Mode::Dedicated,
                Mode::Integrated,
                Mode::Auto,
            ] {
                it.apply(mode, &f.recipes, &f.paths).unwrap();
                assert_eq!(it.current(&f.paths), mode, "{} {mode:?}", it.id);
                if it.id == "org.example.Dbus.desktop" && mode == Mode::Dedicated {
                    let svc =
                        fs::read_to_string(f.paths.local_dbus().join("org.example.Dbus.service"))
                            .unwrap();
                    assert!(
                        svc.contains("Exec=/usr/bin/env ")
                            && svc.contains("__NV_PRIME_RENDER_OFFLOAD=1")
                    );
                    assert!(
                        svc.contains("--gapplication-service")
                            && !svc.contains("X-GpuPicker-Copy=")
                    );
                }
                if it.id == "org.example.Plain.desktop" && mode == Mode::Dedicated {
                    let d = fs::read_to_string(f.paths.local_apps().join(&it.id)).unwrap();
                    assert_eq!(d.matches("Exec=/usr/bin/env ").count(), 2, "actions too");
                    assert!(
                        d.contains("PrefersNonDefaultGPU=true") && d.contains("Name[es]=Plain ES")
                    );
                }
            }
        }
        // "Automatic" leaves no copies behind and restores the game's own arguments
        let ud = &f.paths.user_data;
        for p in [
            "applications/org.example.Plain.desktop",
            "applications/kde-sub.desktop",
            "dbus-1/services/org.example.Dbus.service",
            "flatpak/overrides/org.example.Flat",
        ] {
            assert!(!ud.join(p).exists(), "{p} left behind");
        }
        let gj: Value = serde_json::from_str(
            &fs::read_to_string(ud.join("faugus-launcher/games.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(gj[0]["launch_arguments"], "PROTON_LOG=1");
        assert_eq!(gj[0]["extra"][1], "ñ");
        assert_eq!(gj[0]["gpu"], "");
    }

    #[test]
    fn user_override_edited_in_place() {
        let f = fixture();
        // a hand-written override (no marker) must be kept, only its GPU vars change
        write(
            &f.paths.local_apps().join("org.example.Plain.desktop"),
            "[Desktop Entry]\nType=Application\nName=Plain\nExec=/usr/bin/env FOO=1 __GLX_VENDOR_LIBRARY_NAME=mesa true plain\n",
        );
        let (_, mut apps) = collect(&f.paths);
        let it = apps
            .iter_mut()
            .find(|a| a.id == "org.example.Plain.desktop")
            .unwrap();
        assert_eq!(it.current(&f.paths), Mode::Integrated);
        it.apply(Mode::Auto, &f.recipes, &f.paths).unwrap();
        let d = fs::read_to_string(f.paths.local_apps().join("org.example.Plain.desktop")).unwrap();
        assert!(d.contains("Exec=/usr/bin/env FOO=1 true plain"), "{d}");
        assert_eq!(it.current(&f.paths), Mode::Auto);
    }

    #[test]
    fn flatpak_keeps_other_overrides() {
        let f = fixture();
        write(
            &f.paths.flatpak_overrides().join("org.example.Flat"),
            "[Context]\ndevices=all;\n",
        );
        let (_, mut apps) = collect(&f.paths);
        let it = apps
            .iter_mut()
            .find(|a| a.id == "org.example.Flat.desktop")
            .unwrap();
        it.apply(Mode::Dedicated, &f.recipes, &f.paths).unwrap();
        it.apply(Mode::Auto, &f.recipes, &f.paths).unwrap();
        let s = fs::read_to_string(f.paths.flatpak_overrides().join("org.example.Flat")).unwrap();
        assert!(
            s.contains("devices=all;") && !s.contains("Environment"),
            "{s}"
        );
    }
}

#[cfg(test)]
mod exec_program_tests {
    #[test]
    fn quoted_program() {
        assert_eq!(super::exec_program(r#""/mnt/a b/App" --x"#), "/mnt/a b/App");
        assert_eq!(
            super::exec_program(r#""/x/say \"hi\"" y"#),
            r#"/x/say "hi""#
        );
        assert_eq!(super::exec_program("  foo %U"), "foo");
    }
}
