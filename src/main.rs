// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Alejandro Infante
//! GPU Picker — sobre todo eficiente.
//! Choose, per application, whether it runs on the integrated GPU (power saving) or the
//! dedicated GPU (high performance) on hybrid-graphics Linux laptops.

mod apps;
mod exec;
mod gpu;
mod i18n;
mod intro;
mod status;
mod ui;

use gpu::{Mode, Recipes, SearchDirs};

const HELP: &str = "\
GPU Picker — per-app GPU selection for hybrid-graphics laptops. Sobre todo eficiente.

Usage: gpu-picker [--detect | --version | --help]
  (no option)  open the window
  --detect     print the detected GPUs and the variables used for each mode
  --list       print every app/game and its current mode
  --version    print the version
";

fn detect() {
    let g = gpu::detect(&gpu::default_sysfs());
    let all: Vec<String> = g.all.iter().map(gpu::Gpu::describe).collect();
    println!(
        "GPUs: {}",
        if all.is_empty() {
            "none".into()
        } else {
            all.join(", ")
        }
    );
    let (Some(i), Some(d)) = (g.integrated, g.dedicated) else {
        println!("No hybrid graphics (needs an integrated and a dedicated GPU).");
        return;
    };
    println!("integrated: {} | dedicated: {}", i.describe(), d.describe());
    let r = Recipes::new(i, d, &SearchDirs::from_env());
    for (m, n) in [
        (Mode::Integrated, "integrated"),
        (Mode::Dedicated, "dedicated"),
    ] {
        println!("\n[{n}]");
        for (k, v) in r.native(m) {
            println!("  {k}={v}");
        }
    }
}

/// Keep our own window off the dedicated GPU, and light: a list of settings doesn't need GPU
/// rendering, and GTK's software renderer avoids loading the GPU drivers (~50 MB less RAM).
/// Set GPU_PICKER_ANY_GPU=1 to skip all of this.
fn keep_self_on_igpu() {
    if std::env::var_os("GPU_PICKER_ANY_GPU").is_some() {
        return;
    }
    // SAFETY: called at the very start of main, before any other thread exists.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    let g = gpu::detect(&gpu::default_sysfs());
    if let (Some(i), Some(d)) = (g.integrated, g.dedicated) {
        for (k, v) in Recipes::new(i, d, &SearchDirs::from_env()).native(Mode::Integrated) {
            if k != "LIBVA_DRIVER_NAME" {
                // SAFETY: called at the very start of main, before any other thread exists.
                unsafe { std::env::set_var(k, v) };
            }
        }
    }
}

fn main() -> std::process::ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return std::process::ExitCode::SUCCESS;
        }
        Some("--detect") => {
            detect();
            return std::process::ExitCode::SUCCESS;
        }
        Some("--list") => {
            let paths = apps::Paths::from_env();
            let (games, list) = apps::collect(&paths);
            for it in games.iter().chain(&list) {
                let m = match it.current(&paths) {
                    Mode::Auto => "auto",
                    Mode::Integrated => "integrated",
                    Mode::Dedicated => "dedicated",
                };
                println!("{m:<11} {}\t{}", it.name, it.id);
            }
            return std::process::ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            print!("{HELP}");
            return std::process::ExitCode::SUCCESS;
        }
        Some(other) => {
            eprint!("unknown option {other}\n\n{HELP}");
            return std::process::ExitCode::from(2);
        }
        None => {}
    }
    keep_self_on_igpu();
    if ui::run() == gtk::glib::ExitCode::SUCCESS {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
