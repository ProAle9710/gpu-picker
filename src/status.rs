// SPDX-License-Identifier: GPL-3.0-or-later
//! Who is using the dedicated GPU, read from /proc without touching the GPU itself.

use crate::gpu::{Gpu, read};
use std::collections::BTreeSet;
use std::fs;

/// Compositors / display servers keep the dGPU nodes open all the time (and the GPU can still
/// runtime-suspend), so listing them as "users" would only be noise.
const COMPOSITORS: &[&str] = &[
    "gnome-shell",
    "kwin_wayland",
    "kwin_x11",
    "Xorg",
    "Xwayland",
    "X",
    "sway",
    "Hyprland",
    "mutter",
    "weston",
    "labwc",
    "wayfire",
    "river",
    "niri",
    "cosmic-comp",
    "gamescope",
    "gdm-wayland-ses",
    "sddm-greeter",
    "nvidia-powerd",
    "nvidia-persiste",
    "switcheroo-cont",
];

fn pids() -> impl Iterator<Item = String> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

fn is_nvidia_gpu_node(t: &str) -> bool {
    // /dev/nvidia0, /dev/nvidia1… (nvidiactl and nvidia-modeset are shared, not per GPU)
    t.strip_prefix("/dev/nvidia")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn dgpu_users(gpu: &Gpu) -> BTreeSet<String> {
    let nodes = gpu.device_nodes();
    let nv = gpu.nvidia_proprietary();
    let mut users = BTreeSet::new();
    for pid in pids() {
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        let uses = fds.flatten().any(|fd| {
            fs::read_link(fd.path())
                .map(|t| {
                    let t = t.to_string_lossy();
                    nodes.contains(t.as_ref()) || (nv && is_nvidia_gpu_node(&t))
                })
                .unwrap_or(false)
        });
        if uses {
            let comm = read(format!("/proc/{pid}/comm"));
            if !COMPOSITORS.contains(&comm.as_str()) {
                users.insert(if comm.is_empty() { pid } else { comm });
            }
        }
    }
    users
}

pub fn faugus_running() -> bool {
    pids().any(|pid| {
        let Ok(cmd) = fs::read(format!("/proc/{pid}/cmdline")) else {
            return false;
        };
        let args: Vec<&[u8]> = cmd.split(|b| *b == 0).collect();
        let base = |a: &[u8]| {
            a.rsplit(|b| *b == b'/')
                .next()
                .map(<[u8]>::to_vec)
                .unwrap_or_default()
        };
        args.iter().take(2).any(|a| {
            matches!(
                base(a).as_slice(),
                b"faugus-launcher" | b"faugus_launcher.py"
            )
        }) && !args.iter().any(|a| *a == b"--game")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn nvidia_nodes() {
        assert!(super::is_nvidia_gpu_node("/dev/nvidia0"));
        assert!(!super::is_nvidia_gpu_node("/dev/nvidiactl"));
        assert!(!super::is_nvidia_gpu_node("/dev/nvidia-modeset"));
        assert!(!super::is_nvidia_gpu_node("/dev/nvidia"));
    }
}
