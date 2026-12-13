# SPDX-License-Identifier: GPL-3.0-or-later
APP      := io.github.proale9710.GpuPicker
VERSION  := $(shell python3 -c "import re;print(re.search(r'__version__ = \"(.+?)\"', open('gpu_picker.py').read())[1])")
PREFIX   ?= /usr
BINDIR   ?= $(PREFIX)/bin
DATADIR  ?= $(PREFIX)/share
DESTDIR  ?=
DIST     := dist

.PHONY: all install uninstall test tarball rpm deb clean

all:

test:
	python3 -m unittest discover -s tests -v

install:
	install -Dm755 gpu_picker.py $(DESTDIR)$(BINDIR)/gpu-picker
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
	rpmbuild -bb packaging/gpu-picker.spec --define "_topdir $(CURDIR)/$(DIST)/rpmbuild" --define "pkg_version $(VERSION)" --define "dist %{nil}"
	cp $(DIST)/rpmbuild/RPMS/noarch/*.rpm $(DIST)/

deb:
	VERSION=$(VERSION) packaging/build-deb.sh $(DIST)

clean:
	rm -rf $(DIST)
