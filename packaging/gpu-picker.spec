%{!?pkg_version: %global pkg_version 2.0.0}
# the release profile already strips the binary
%global debug_package %{nil}

Name:           gpu-picker
Version:        %{pkg_version}
Release:        1%{?dist}
Summary:        Choose the integrated or dedicated GPU for each app
License:        GPL-3.0-or-later
URL:            https://github.com/ProAle9710/gpu-picker
Source0:        %{name}-%{version}.tar.gz
ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  make
BuildRequires:  pkgconfig(gtk4) >= 4.12
BuildRequires:  pkgconfig(libadwaita-1) >= 1.4
BuildRequires:  desktop-file-utils
BuildRequires:  appstream
Requires:       hicolor-icon-theme
Recommends:     hwdata

%description
Sobre todo eficiente. Per-application GPU selection for hybrid-graphics Linux
laptops, like the Graphics settings page in Windows. Supports Intel/AMD
integrated graphics with NVIDIA (proprietary or nouveau) or AMD dedicated
graphics; native, D-Bus and Flatpak apps and Faugus Launcher games. Settings
live in the user's home folder.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --locked

%install
%make_install PREFIX=%{_prefix}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.proale9710.GpuPicker.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/io.github.proale9710.GpuPicker.metainfo.xml
cargo test --release --locked

%files
%license LICENSE
%doc README.md
%{_bindir}/gpu-picker
%{_datadir}/applications/io.github.proale9710.GpuPicker.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.proale9710.GpuPicker.svg
%{_metainfodir}/io.github.proale9710.GpuPicker.metainfo.xml

%changelog
* Sat Dec 26 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 2.1.1-1
- Opening transition: tell apart two GPUs of the same vendor

* Sat Dec 26 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 2.1.0-1
- GPU choices are no longer cut off
- Show commercial GPU names; short opening transition

* Sun Dec 13 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 2.0.0-1
- Rewritten in Rust: no Python needed, less memory, software-rendered window
- New --list option

* Sun Dec 13 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 1.0.1-1
- Fix crash listing apps with GLib < 2.86

* Sun Dec 13 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 1.0.0-1
- First release
