CARGO   ?= cargo
PREFIX  ?= /usr/local
BINDIR  ?= $(PREFIX)/bin
CONFDIR ?= /etc/rustman
DESTDIR ?=

.PHONY: all build release test clippy install uninstall clean

all: build

build:
	$(CARGO) build --workspace

release:
	$(CARGO) build --release --workspace

test:
	$(CARGO) test --workspace

clippy:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

install: release
	install -d "$(DESTDIR)$(BINDIR)" "$(DESTDIR)$(CONFDIR)"
	install -m 755 \
		target/release/rustman \
		target/release/pacman \
		target/release/pacman-conf \
		target/release/vercmp \
		target/release/repo-add \
		target/release/repo-remove \
		target/release/rustman-repo-add \
		target/release/rustman-mkpkg \
		target/release/sunrise-install \
		"$(DESTDIR)$(BINDIR)/"
	install -m 644 etc/rustman/rustman.conf etc/rustman/mirrorlist etc/rustman/mirrorlist-arch "$(DESTDIR)$(CONFDIR)/"

uninstall:
	rm -f \
		"$(DESTDIR)$(BINDIR)/rustman" \
		"$(DESTDIR)$(BINDIR)/pacman" \
		"$(DESTDIR)$(BINDIR)/pacman-conf" \
		"$(DESTDIR)$(BINDIR)/vercmp" \
		"$(DESTDIR)$(BINDIR)/repo-add" \
		"$(DESTDIR)$(BINDIR)/repo-remove" \
		"$(DESTDIR)$(BINDIR)/rustman-repo-add" \
		"$(DESTDIR)$(BINDIR)/rustman-mkpkg"

clean:
	$(CARGO) clean
