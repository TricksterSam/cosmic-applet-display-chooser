PREFIX ?= $(HOME)/.local
DESTDIR ?=
APP_ID = io.github.trickstersam.CosmicDisplayChooser

.PHONY: build install uninstall

build:
	cargo build --release --locked

install: build
	install -Dm755 target/release/cosmic-display-chooser "$(DESTDIR)$(PREFIX)/bin/cosmic-display-chooser"
	install -d "$(DESTDIR)$(PREFIX)/share/applications"
	sed 's|^Exec=.*|Exec="$(PREFIX)/bin/cosmic-display-chooser"|' data/$(APP_ID).desktop > "$(DESTDIR)$(PREFIX)/share/applications/$(APP_ID).desktop"

uninstall:
	rm -f "$(DESTDIR)$(PREFIX)/bin/cosmic-display-chooser" "$(DESTDIR)$(PREFIX)/share/applications/$(APP_ID).desktop"
