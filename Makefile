# SPDX-License-Identifier: GPL-3.0-or-later
APP      := io.github.proale9710.GpuPicker
VERSION  := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
PREFIX   ?= /usr
BINDIR   ?= $(PREFIX)/bin
DATADIR  ?= $(PREFIX)/share
DESTDIR  ?=
DIST     := dist
RPMFLAGS ?=
BIN      := target/release/gpu-picker

.PHONY: all build install uninstall test lint tarball rpm deb clean

all: build

build:
	cargo build --release --locked

test:
	cargo test --locked

lint:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

# install does not build: run `make` first (keeps `sudo make install` from compiling as root)
install:
	test -x $(BIN) || { echo "run 'make' first" >&2; exit 1; }
	install -Dm755 $(BIN) $(DESTDIR)$(BINDIR)/gpu-picker
	install -Dm644 data/$(APP).svg $(DESTDIR)$(DATADIR)/icons/hicolor/scalable/apps/$(APP).svg
	install -Dm644 data/$(APP).metainfo.xml $(DESTDIR)$(DATADIR)/metainfo/$(APP).metainfo.xml
	install -dm755 $(DESTDIR)$(DATADIR)/applications
	sed 's|@BINDIR@|$(BINDIR)|' data/$(APP).desktop > $(DESTDIR)$(DATADIR)/applications/$(APP).desktop
	chmod 644 $(DESTDIR)$(DATADIR)/applications/$(APP).desktop

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/gpu-picker \
	      $(DESTDIR)$(DATADIR)/icons/hicolor/scalable/apps/$(APP).svg \
	      $(DESTDIR)$(DATADIR)/metainfo/$(APP).metainfo.xml \
	      $(DESTDIR)$(DATADIR)/applications/$(APP).desktop

tarball:
	mkdir -p $(DIST)
	git archive --format=tar.gz --prefix=gpu-picker-$(VERSION)/ -o $(DIST)/gpu-picker-$(VERSION).tar.gz HEAD

rpm: tarball
	mkdir -p $(DIST)/rpmbuild/SOURCES
	cp $(DIST)/gpu-picker-$(VERSION).tar.gz $(DIST)/rpmbuild/SOURCES/
	rpmbuild -bb $(RPMFLAGS) packaging/gpu-picker.spec --define "_topdir $(CURDIR)/$(DIST)/rpmbuild" \
	  --define "pkg_version $(VERSION)" --define "dist %{nil}"
	cp $(DIST)/rpmbuild/RPMS/*/*.rpm $(DIST)/

deb: build
	VERSION=$(VERSION) packaging/build-deb.sh $(DIST)

clean:
	rm -rf $(DIST)
