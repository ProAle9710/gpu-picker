// SPDX-License-Identifier: GPL-3.0-or-later
//! GPU detection (sysfs only: never opens a GPU device, so it never wakes one up)
//! and the environment variables that select each GPU.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const INTEL: &str = "0x8086";
pub const AMD: &str = "0x1002";
pub const NVIDIA: &str = "0x10de";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto = 0,
    Integrated = 1,
    Dedicated = 2,
}

impl Mode {
    pub fn from_index(i: u32) -> Mode {
        match i {
            1 => Mode::Integrated,
            2 => Mode::Dedicated,
            _ => Mode::Auto,
        }
    }
}

/// Every variable this tool may set; they are all removed before applying a new mode.
pub const GPU_VARS: &[&str] = &[
    "__EGL_VENDOR_LIBRARY_FILENAMES",
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
    "__GLX_VENDOR_LIBRARY_NAME",
    "LIBVA_DRIVER_NAME",
    "__NV_PRIME_RENDER_OFFLOAD",
    "__VK_LAYER_NV_optimus",
    "DRI_PRIME",
    "MESA_VK_DEVICE_SELECT",
    "DXVK_FILTER_DEVICE_NAME",
    "VKD3D_FILTER_DEVICE_NAME",
];

pub fn is_gpu_var(k: &str) -> bool {
    GPU_VARS.contains(&k)
}

pub type Env = Vec<(String, String)>;

pub(crate) fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct Gpu {
    pub path: PathBuf,
    pub vendor: String,
    pub device: String,
    pub boot_vga: bool,
    pub driver: String,
    pub drm: Vec<String>,
}

impl Gpu {
    fn load(path: &Path) -> Gpu {
        let driver = fs::read_link(path.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let mut drm: Vec<String> = fs::read_dir(path.join("drm"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        drm.sort();
        Gpu {
            path: path.to_path_buf(),
            vendor: read(path.join("vendor")),
            device: read(path.join("device")),
            boot_vga: read(path.join("boot_vga")) == "1",
            driver,
            drm,
        }
    }

    /// "10de:25a5", the format used by MESA_VK_DEVICE_SELECT.
    pub fn pci_id(&self) -> String {
        let strip = |s: &str| s.trim_start_matches("0x").to_string();
        format!("{}:{}", strip(&self.vendor), strip(&self.device))
    }

    pub fn vendor_name(&self) -> &str {
        match self.vendor.as_str() {
            INTEL => "Intel",
            AMD => "AMD",
            NVIDIA => "NVIDIA",
            v => v,
        }
    }

    pub fn nvidia_proprietary(&self) -> bool {
        self.vendor == NVIDIA && self.driver == "nvidia"
    }

    pub fn runtime_status(&self) -> String {
        let s = read(self.path.join("power/runtime_status"));
        if s.is_empty() { "unknown".into() } else { s }
    }

    pub fn device_nodes(&self) -> BTreeSet<String> {
        self.drm
            .iter()
            .filter(|n| n.starts_with("card") || n.starts_with("renderD"))
            .map(|n| format!("/dev/dri/{n}"))
            .collect()
    }

    /// Commercial name, "NVIDIA RTX 3050 Mobile"; the PCI ID when the system can't name it.
    pub fn title(&self) -> String {
        ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
            .iter()
            .find_map(|p| fs::read(p).ok())
            .and_then(|db| model_name(&String::from_utf8_lossy(&db), &self.pci_id()))
            .map(|m| format!("{} {m}", self.vendor_name()))
            .unwrap_or_else(|| self.describe())
    }

    pub fn describe(&self) -> String {
        let drv = if self.driver.is_empty() {
            "no driver"
        } else {
            &self.driver
        };
        format!("{} {} ({})", self.vendor_name(), self.pci_id(), drv)
    }
}

/// Look up "10de:25a5" in the text of pci.ids: "GA107M [GeForce RTX 3050 Mobile]" gives
/// "RTX 3050 Mobile".
fn model_name(db: &str, pci_id: &str) -> Option<String> {
    let (vendor, device) = pci_id.split_once(':')?;
    let (vendor, device) = (format!("{vendor}  "), format!("\t{device}  "));
    let name = db
        .lines()
        .skip_while(|l| !l.starts_with(&vendor))
        .skip(1)
        .take_while(|l| l.starts_with(['\t', '#']))
        .find_map(|l| l.strip_prefix(&device))?;
    let name = match name.split_once('[') {
        Some((_, marketing)) => marketing.split(']').next().unwrap_or(marketing),
        None => name,
    };
    // The caller already puts the vendor in front ("Intel Arc Graphics", "AMD Radeon PRO V710")
    let name = ["GeForce ", "Intel ", "AMD "]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .unwrap_or(name);
    Some(name.strip_suffix(" Graphics").unwrap_or(name).to_string())
}

pub struct Gpus {
    pub integrated: Option<Gpu>,
    pub dedicated: Option<Gpu>,
    pub all: Vec<Gpu>,
}

pub fn default_sysfs() -> PathBuf {
    std::env::var_os("GPU_PICKER_SYSFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/sys/bus/pci/devices"))
}

pub fn detect(sysfs: &Path) -> Gpus {
    let mut paths: Vec<PathBuf> = fs::read_dir(sysfs)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    paths.sort();
    let all: Vec<Gpu> = paths
        .iter()
        .filter(|p| read(p.join("class")).starts_with("0x03"))
        .map(|p| Gpu::load(p))
        .collect();
    if all.len() < 2 {
        return Gpus {
            integrated: None,
            dedicated: None,
            all,
        };
    }
    // The integrated GPU is the boot VGA device; fall back to Intel, then to the first one.
    let ii = all
        .iter()
        .position(|g| g.boot_vga)
        .or_else(|| all.iter().position(|g| g.vendor == INTEL))
        .unwrap_or(0);
    let others: Vec<&Gpu> = all
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != ii)
        .map(|(_, g)| g)
        .collect();
    let dedicated = others
        .iter()
        .find(|g| g.vendor == NVIDIA)
        .or(others.first())
        .map(|g| (*g).clone());
    Gpus {
        integrated: Some(all[ii].clone()),
        dedicated,
        all,
    }
}

// ------------------------------------------------------------------ driver files

/// Directories searched for Vulkan ICDs / GLVND vendor files, in priority order.
#[derive(Clone, Debug)]
pub struct SearchDirs {
    pub dirs: Vec<PathBuf>,
}

impl SearchDirs {
    pub fn from_env() -> SearchDirs {
        let mut dirs = vec![PathBuf::from("/etc")];
        let cfg = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
        dirs.extend(cfg.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
        dirs.push(crate::apps::user_data_dir());
        let data = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        dirs.extend(data.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
        SearchDirs { dirs }
    }

    fn vk_icds(&self, gpu: &Gpu) -> Vec<String> {
        let prefixes: &[&str] = match gpu.vendor.as_str() {
            INTEL => &["intel_icd", "intel_hasvk_icd"],
            AMD => &["radeon_icd", "amd_icd"],
            // only the ICD of the driver actually bound
            NVIDIA if gpu.nvidia_proprietary() => &["nvidia_icd"],
            NVIDIA => &["nouveau_icd"],
            _ => &[],
        };
        let mut seen = BTreeSet::new();
        let mut out = vec![];
        for base in &self.dirs {
            let Ok(rd) = fs::read_dir(base.join("vulkan/icd.d")) else {
                continue;
            };
            let mut names: Vec<(String, PathBuf)> = rd
                .flatten()
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                .filter(|(n, _)| n.ends_with(".json"))
                .collect();
            names.sort();
            for (name, path) in names {
                if prefixes.iter().any(|p| name.starts_with(p)) && seen.insert(name) {
                    out.push(path.to_string_lossy().into_owned());
                }
            }
        }
        out
    }

    fn egl_vendor(&self, name: &str) -> Option<String> {
        self.dirs
            .iter()
            .map(|d| d.join("glvnd/egl_vendor.d").join(name))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    }
}

fn va_driver_installed(name: &str) -> bool {
    let file = format!("{name}_drv_video.so");
    let mut dirs: Vec<PathBuf> = [
        "/usr/lib64/dri",
        "/usr/lib/dri",
        "/usr/lib64/dri-nonfree",
        "/usr/lib/dri-nonfree",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Ok(rd) = fs::read_dir("/usr/lib") {
        dirs.extend(rd.flatten().map(|e| e.path().join("dri"))); // Debian multiarch
    }
    dirs.iter().any(|d| d.join(&file).is_file())
}

/// The environment for each mode on this machine.
pub struct Recipes {
    pub igpu: Gpu,
    pub dgpu: Gpu,
    mesa_egl: Option<String>,
    nvidia_egl: Option<String>,
    igpu_icds: Vec<String>,
    dgpu_icds: Vec<String>,
    va_driver: Option<&'static str>,
}

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

impl Recipes {
    pub fn new(igpu: Gpu, dgpu: Gpu, dirs: &SearchDirs) -> Recipes {
        let igpu_icds = dirs.vk_icds(&igpu);
        // AMD + AMD: the same ICD drives both GPUs, MESA_VK_DEVICE_SELECT picks one
        let dgpu_icds = if dgpu.vendor == igpu.vendor {
            vec![]
        } else {
            dirs.vk_icds(&dgpu)
        };
        let va_driver = match igpu.vendor.as_str() {
            INTEL if va_driver_installed("iHD") => Some("iHD"),
            AMD if va_driver_installed("radeonsi") => Some("radeonsi"),
            _ => None,
        };
        Recipes {
            mesa_egl: dirs.egl_vendor("50_mesa.json"),
            nvidia_egl: dirs.egl_vendor("10_nvidia.json"),
            igpu,
            dgpu,
            igpu_icds,
            dgpu_icds,
            va_driver,
        }
    }

    fn vk(files: &[String]) -> Env {
        if files.is_empty() {
            return vec![];
        }
        let v = files.join(":");
        // VK_DRIVER_FILES (loader >= 1.3.207) and the older VK_ICD_FILENAMES
        vec![kv("VK_DRIVER_FILES", v.clone()), kv("VK_ICD_FILENAMES", v)]
    }

    /// Variables for native apps and games.
    pub fn native(&self, mode: Mode) -> Env {
        match mode {
            Mode::Auto => vec![],
            Mode::Integrated => {
                let mut env = vec![];
                if let Some(e) = &self.mesa_egl {
                    env.push(kv("__EGL_VENDOR_LIBRARY_FILENAMES", e.clone()));
                }
                env.extend(Self::vk(&self.igpu_icds));
                env.push(kv("__GLX_VENDOR_LIBRARY_NAME", "mesa"));
                env.push(kv("MESA_VK_DEVICE_SELECT", self.igpu.pci_id()));
                if let Some(va) = self.va_driver {
                    env.push(kv("LIBVA_DRIVER_NAME", va));
                }
                env
            }
            Mode::Dedicated => {
                // list the integrated ICDs too: undoes an inherited "integrated only" list
                let icds: Vec<String> = self
                    .dgpu_icds
                    .iter()
                    .chain(&self.igpu_icds)
                    .cloned()
                    .collect();
                let mut env = vec![];
                if self.dgpu.nvidia_proprietary() {
                    let egl: Vec<String> = [&self.nvidia_egl, &self.mesa_egl]
                        .iter()
                        .filter_map(|e| (*e).clone())
                        .collect();
                    if !egl.is_empty() {
                        env.push(kv("__EGL_VENDOR_LIBRARY_FILENAMES", egl.join(":")));
                    }
                    env.extend(Self::vk(&icds));
                    env.extend([
                        kv("__NV_PRIME_RENDER_OFFLOAD", "1"),
                        kv("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
                        kv("__VK_LAYER_NV_optimus", "NVIDIA_only"),
                        kv("DRI_PRIME", "1"),
                        kv("MESA_VK_DEVICE_SELECT", self.dgpu.pci_id()),
                        kv("DXVK_FILTER_DEVICE_NAME", "NVIDIA"),
                        kv("VKD3D_FILTER_DEVICE_NAME", "NVIDIA"),
                    ]);
                } else {
                    // Mesa driver on the dedicated GPU (AMD, nouveau): PRIME via DRI_PRIME
                    if let Some(e) = &self.mesa_egl {
                        env.push(kv("__EGL_VENDOR_LIBRARY_FILENAMES", e.clone()));
                    }
                    env.extend(Self::vk(&icds));
                    env.extend([
                        kv("__GLX_VENDOR_LIBRARY_NAME", "mesa"),
                        kv("DRI_PRIME", "1"),
                        kv("MESA_VK_DEVICE_SELECT", format!("{}!", self.dgpu.pci_id())),
                    ]);
                }
                env
            }
        }
    }

    /// Variables for Flatpak apps: drivers live in the GL runtime extensions, at sandbox paths.
    pub fn flatpak(&self, mode: Mode) -> Env {
        let arch = std::env::consts::ARCH;
        let gl = format!("/usr/lib/{arch}-linux-gnu/GL");
        match mode {
            Mode::Auto => vec![],
            Mode::Integrated => {
                let mut env = vec![kv(
                    "__EGL_VENDOR_LIBRARY_FILENAMES",
                    format!("{gl}/default/share/glvnd/egl_vendor.d/50_mesa.json"),
                )];
                let names: BTreeSet<String> = self
                    .igpu_icds
                    .iter()
                    .filter_map(|p| {
                        Path::new(p)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    })
                    .filter(|n| n.contains(arch))
                    .collect();
                if !names.is_empty() {
                    let v: Vec<String> = names
                        .iter()
                        .map(|n| format!("{gl}/vulkan/icd.d/{n}"))
                        .collect();
                    env.push(kv("VK_DRIVER_FILES", v.join(":")));
                }
                env.push(kv("__GLX_VENDOR_LIBRARY_NAME", "mesa"));
                env.push(kv("MESA_VK_DEVICE_SELECT", self.igpu.pci_id()));
                env
            }
            Mode::Dedicated if self.dgpu.nvidia_proprietary() => vec![
                kv("__NV_PRIME_RENDER_OFFLOAD", "1"),
                kv("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
                kv("__VK_LAYER_NV_optimus", "NVIDIA_only"),
            ],
            Mode::Dedicated => vec![
                kv("DRI_PRIME", "1"),
                kv("MESA_VK_DEVICE_SELECT", format!("{}!", self.dgpu.pci_id())),
            ],
        }
    }
}

/// Guess the mode an environment selects.
pub fn mode_from_env(env: &HashMap<String, String>) -> Mode {
    let get = |k: &str| env.get(k).map(String::as_str).unwrap_or("");
    if get("__NV_PRIME_RENDER_OFFLOAD") == "1" || get("__GLX_VENDOR_LIBRARY_NAME") == "nvidia" {
        return Mode::Dedicated;
    }
    let prime = get("DRI_PRIME");
    if !prime.is_empty() && prime != "0" {
        return Mode::Dedicated;
    }
    if prime == "0" {
        return Mode::Integrated;
    }
    let egl = get("__EGL_VENDOR_LIBRARY_FILENAMES");
    if (!egl.is_empty() && !egl.contains("nvidia"))
        || get("__GLX_VENDOR_LIBRARY_NAME") == "mesa"
        || !get("VK_DRIVER_FILES").is_empty()
        || !get("VK_ICD_FILENAMES").is_empty()
    {
        return Mode::Integrated;
    }
    Mode::Auto
}

pub fn nvidia_driver_version() -> String {
    read("/sys/module/nvidia/version")
}

/// The Flatpak GL extension matching the host NVIDIA driver, and whether it is installed.
pub fn flatpak_nvidia_ext() -> Option<(String, bool)> {
    let ver = nvidia_driver_version();
    if ver.is_empty() {
        return None;
    }
    let ext = format!(
        "org.freedesktop.Platform.GL.nvidia-{}",
        ver.replace('.', "-")
    );
    let bases = [
        PathBuf::from("/var/lib/flatpak/runtime"),
        crate::apps::user_data_dir().join("flatpak/runtime"),
    ];
    let ok = bases.iter().any(|b| b.join(&ext).is_dir());
    Some((ext, ok))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn model_names_from_pci_ids() {
        let db = "# list\n1002  AMD\n\t25a5  Wrong vendor\n\
                  10de  NVIDIA Corporation\n\t25a5  GA107M [GeForce RTX 3050 Mobile]\n\
                  \t\t1028 0b19  Subsystem\n\
                  8086  Intel Corporation\n\t46a6  Alder Lake-P GT2 [Iris Xe Graphics]\n\
                  \t0046  Core Processor\n\t7d55  Meteor Lake-P [Intel Arc Graphics]\n\
                  \t7d45  Meteor Lake-P [Intel Graphics]\n";
        let name = |id| model_name(db, id);
        assert_eq!(name("10de:25a5").as_deref(), Some("RTX 3050 Mobile"));
        assert_eq!(name("8086:46a6").as_deref(), Some("Iris Xe"));
        assert_eq!(name("8086:0046").as_deref(), Some("Core Processor"));
        assert_eq!(name("8086:7d55").as_deref(), Some("Arc"));
        assert_eq!(name("8086:7d45").as_deref(), Some("Graphics"));
        assert_eq!(name("10de:46a6"), None);
        assert_eq!(name(":"), None);
    }

    // (addr, vendor, device, boot_vga, driver, class)
    type Dev = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    );
    pub const COMBOS: &[(&str, &[Dev])] = &[
        (
            "intel+nvidia",
            &[
                ("0000:00:02.0", INTEL, "0x46a6", "1", "i915", "0x030000"),
                ("0000:01:00.0", NVIDIA, "0x25a5", "0", "nvidia", "0x030200"),
            ],
        ),
        (
            "amd+amd",
            &[
                ("0000:05:00.0", AMD, "0x1638", "1", "amdgpu", "0x030000"),
                ("0000:03:00.0", AMD, "0x73df", "0", "amdgpu", "0x030000"),
            ],
        ),
        (
            "amd+nvidia",
            &[
                ("0000:05:00.0", AMD, "0x1638", "1", "amdgpu", "0x030000"),
                ("0000:01:00.0", NVIDIA, "0x2520", "0", "nvidia", "0x030200"),
            ],
        ),
        (
            "intel+nouveau",
            &[
                ("0000:00:02.0", INTEL, "0x9a49", "1", "i915", "0x030000"),
                ("0000:01:00.0", NVIDIA, "0x1f95", "0", "nouveau", "0x030200"),
            ],
        ),
        (
            "intel+amd",
            &[
                ("0000:00:02.0", INTEL, "0x9a49", "1", "i915", "0x030000"),
                ("0000:03:00.0", AMD, "0x73ff", "0", "amdgpu", "0x038000"),
            ],
        ),
        (
            "intel-only",
            &[("0000:00:02.0", INTEL, "0x9a49", "1", "i915", "0x030000")],
        ),
    ];

    pub fn make_sysfs(root: &Path, combo: &str) -> PathBuf {
        let devs = COMBOS.iter().find(|(n, _)| *n == combo).unwrap().1;
        let sys = root.join("sys");
        for (addr, vendor, device, boot, driver, class) in devs {
            let d = sys.join(addr);
            fs::create_dir_all(d.join("power")).unwrap();
            fs::create_dir_all(d.join("drm/renderD128")).unwrap();
            let drv = root.join("drivers").join(driver);
            fs::create_dir_all(&drv).unwrap();
            symlink(&drv, d.join("driver")).unwrap();
            for (f, v) in [
                ("vendor", *vendor),
                ("device", *device),
                ("class", *class),
                ("power/runtime_status", "suspended"),
            ] {
                fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
            if class.starts_with("0x0300") {
                fs::write(d.join("boot_vga"), format!("{boot}\n")).unwrap();
            }
        }
        // a non-GPU device that must be ignored
        fs::create_dir_all(sys.join("0000:00:1f.3")).unwrap();
        fs::write(sys.join("0000:00:1f.3/class"), "0x040300\n").unwrap();
        sys
    }

    pub fn make_share(root: &Path) -> SearchDirs {
        let share = root.join("share");
        fs::create_dir_all(share.join("vulkan/icd.d")).unwrap();
        fs::create_dir_all(share.join("glvnd/egl_vendor.d")).unwrap();
        for n in [
            "intel_icd.x86_64.json",
            "intel_hasvk_icd.x86_64.json",
            "radeon_icd.x86_64.json",
            "nvidia_icd.json",
            "nouveau_icd.x86_64.json",
            "lvp_icd.x86_64.json",
        ] {
            fs::write(share.join("vulkan/icd.d").join(n), "{}").unwrap();
        }
        for n in ["10_nvidia.json", "50_mesa.json"] {
            fs::write(share.join("glvnd/egl_vendor.d").join(n), "{}").unwrap();
        }
        SearchDirs { dirs: vec![share] }
    }

    fn recipes(root: &Path, combo: &str) -> (Gpus, Option<Recipes>) {
        let sys = make_sysfs(&root.join(combo), combo);
        let gpus = detect(&sys);
        let dirs = make_share(&root.join(combo));
        let r = match (&gpus.integrated, &gpus.dedicated) {
            (Some(i), Some(d)) => Some(Recipes::new(i.clone(), d.clone(), &dirs)),
            _ => None,
        };
        (gpus, r)
    }

    fn map(env: &Env) -> HashMap<String, String> {
        env.iter().cloned().collect()
    }

    #[test]
    fn detects_every_combo() {
        let t = tempfile::tempdir().unwrap();
        for (combo, iv, dv) in [
            ("intel+nvidia", INTEL, NVIDIA),
            ("amd+amd", AMD, AMD),
            ("amd+nvidia", AMD, NVIDIA),
            ("intel+nouveau", INTEL, NVIDIA),
            ("intel+amd", INTEL, AMD),
        ] {
            let (g, _) = recipes(t.path(), combo);
            assert_eq!(g.all.len(), 2, "{combo}");
            assert_eq!(g.integrated.as_ref().unwrap().vendor, iv, "{combo}");
            assert_eq!(g.dedicated.as_ref().unwrap().vendor, dv, "{combo}");
            assert!(g.integrated.unwrap().boot_vga);
        }
    }

    #[test]
    fn single_gpu_has_no_dedicated() {
        let t = tempfile::tempdir().unwrap();
        let (g, r) = recipes(t.path(), "intel-only");
        assert!(g.dedicated.is_none() && r.is_none());
        assert_eq!(g.all.len(), 1);
    }

    #[test]
    fn env_roundtrip_every_combo() {
        let t = tempfile::tempdir().unwrap();
        for combo in [
            "intel+nvidia",
            "amd+amd",
            "amd+nvidia",
            "intel+nouveau",
            "intel+amd",
        ] {
            let (_, r) = recipes(t.path(), combo);
            let r = r.unwrap();
            assert!(r.native(Mode::Auto).is_empty());
            for mode in [Mode::Integrated, Mode::Dedicated] {
                let env = map(&r.native(mode));
                assert_eq!(mode_from_env(&env), mode, "{combo} {mode:?}");
                assert_eq!(
                    mode_from_env(&map(&r.flatpak(mode))),
                    mode,
                    "{combo} flatpak {mode:?}"
                );
                assert!(env.keys().all(|k| is_gpu_var(k)), "{combo}: unknown var");
                let vk = env.get("VK_DRIVER_FILES").cloned().unwrap_or_default();
                match mode {
                    Mode::Integrated => {
                        assert!(
                            !vk.contains("nvidia_icd") && !vk.contains("nouveau_icd"),
                            "{combo}"
                        );
                        assert!(!env["__EGL_VENDOR_LIBRARY_FILENAMES"].contains("10_nvidia"));
                        assert_eq!(env["MESA_VK_DEVICE_SELECT"], r.igpu.pci_id());
                    }
                    _ if r.dgpu.nvidia_proprietary() => {
                        assert_eq!(env["__NV_PRIME_RENDER_OFFLOAD"], "1");
                        assert!(
                            vk.contains("nvidia_icd") && !vk.contains("nouveau"),
                            "{combo}"
                        );
                    }
                    _ => {
                        assert_eq!(env["DRI_PRIME"], "1");
                        assert!(!env.contains_key("__NV_PRIME_RENDER_OFFLOAD"));
                        assert_eq!(
                            env["MESA_VK_DEVICE_SELECT"],
                            format!("{}!", r.dgpu.pci_id())
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn nouveau_uses_nouveau_icd() {
        let t = tempfile::tempdir().unwrap();
        let (_, r) = recipes(t.path(), "intel+nouveau");
        let env = map(&r.unwrap().native(Mode::Dedicated));
        assert!(env["VK_DRIVER_FILES"].contains("nouveau_icd"));
        assert!(!env["VK_DRIVER_FILES"].contains("nvidia_icd"));
    }

    #[test]
    fn legacy_overrides_detected() {
        let env: HashMap<String, String> = [(
            "__EGL_VENDOR_LIBRARY_FILENAMES",
            "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
        )]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(mode_from_env(&env), Mode::Integrated);
        assert_eq!(mode_from_env(&HashMap::new()), Mode::Auto);
    }
}
