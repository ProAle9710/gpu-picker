%{!?pkg_version: %global pkg_version 1.0.1}
Name:           gpu-picker
Version:        %{pkg_version}
Release:        1%{?dist}
Summary:        Choose the integrated or dedicated GPU for each app
License:        GPL-3.0-or-later
URL:            https://github.com/ProAle9710/gpu-picker
Source0:        %{name}-%{version}.tar.gz
BuildArch:      noarch

BuildRequires:  make
BuildRequires:  desktop-file-utils
BuildRequires:  appstream
Requires:       python3
Requires:       python3-gobject
Requires:       gtk4
Requires:       libadwaita >= 1.4
Requires:       hicolor-icon-theme

%description
Per-application GPU selection for hybrid-graphics Linux laptops, like the
Graphics settings page in Windows. Supports Intel/AMD integrated graphics with
NVIDIA (proprietary or nouveau) or AMD dedicated graphics; native, D-Bus,
Flatpak apps and Faugus Launcher games. Settings live in the user's home.

%prep
%autosetup -n %{name}-%{version}

%build

%install
%make_install PREFIX=%{_prefix}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.proale9710.GpuPicker.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/io.github.proale9710.GpuPicker.metainfo.xml
python3 -m unittest discover -s tests

%files
%license LICENSE
%doc README.md
%{_bindir}/gpu-picker
%{_datadir}/applications/io.github.proale9710.GpuPicker.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.proale9710.GpuPicker.svg
%{_metainfodir}/io.github.proale9710.GpuPicker.metainfo.xml

%changelog
* Sun Dec 13 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 1.0.1-1
- Fix crash listing apps with GLib < 2.86

* Sun Dec 13 2026 Alejandro Infante <157030248+ProAle9710@users.noreply.github.com> - 1.0.0-1
- First release
