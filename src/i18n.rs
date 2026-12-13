// SPDX-License-Identifier: GPL-3.0-or-later
//! Tiny built-in translation table (English source strings, Spanish translations).

use std::sync::OnceLock;

fn spanish() -> bool {
    static ES: OnceLock<bool> = OnceLock::new();
    *ES.get_or_init(|| {
        ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|v| !v.is_empty())
            .is_some_and(|v| v.split(':').next().unwrap_or("").starts_with("es"))
    })
}

pub fn tr(s: &'static str) -> &'static str {
    if !spanish() {
        return s;
    }
    match s {
        "Automatic" => "Automático",
        "Power saving" => "Ahorro de energía",
        "High performance" => "Alto rendimiento",
        "Search apps and games…" => "Buscar apps y juegos…",
        "Show only apps with a setting" => "Mostrar solo las que tienen ajuste",
        "Dedicated GPU" => "GPU dedicada",
        "Suspended (off)" => "Suspendida (apagada)",
        "Active" => "Encendida",
        "Used by: " => "La usan: ",
        "No app is using it" => "Ninguna app la está usando",
        "Automatic = whatever the system decides (usually the integrated GPU). Changes apply the next time the app starts: close it completely first." => {
            "Automático = lo que decida el sistema (casi siempre la integrada). Los cambios se aplican la próxima vez que abras la app: ciérrala del todo antes."
        }
        "Games (Faugus Launcher)" => "Juegos (Faugus Launcher)",
        "Applications" => "Aplicaciones",
        "Native" => "Nativa",
        "Flatpak" => "Flatpak",
        "Faugus game" => "Juego de Faugus",
        " · requests the dedicated GPU by default" => " · por defecto pide la dedicada",
        " · install {ext} to use the dedicated GPU" => " · instala {ext} para usar la dedicada",
        "{name}: {mode}. Restart it to apply." => "{name}: {mode}. Reiníciala para aplicarlo.",
        "{name}: Flatpak needs {ext} to use the dedicated GPU" => {
            "{name}: el Flatpak necesita {ext} para usar la dedicada"
        }
        "Could not change {name}: {err}" => "No se pudo cambiar {name}: {err}",
        "Close Faugus Launcher first: it may overwrite this change." => {
            "Cierra Faugus Launcher antes: puede sobrescribir este cambio."
        }
        "No hybrid graphics detected" => "No se detectaron gráficos híbridos",
        "This tool needs two GPUs (integrated + dedicated). Found: {gpus}" => {
            "Esta herramienta necesita dos GPUs (integrada + dedicada). Encontradas: {gpus}"
        }
        "none" => "ninguna",
        "the change was not saved" => "el cambio no se guardó",
        _ => s,
    }
}
