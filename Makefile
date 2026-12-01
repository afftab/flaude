.PHONY: ghostty info build check ui-test complexity app icon bundle-check run clean-ghostty dmg install

ghostty:            ## Build pinned libghostty (cached)
	./scripts/build-ghostty.sh

info: ghostty       ## M0 check: link libghostty and print its version
	cargo run -q -p ghostty-sys --example info

build: ghostty
	cargo build

check:            ## fmt + clippy (debug and release) + tests + gate self-checks
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy --workspace --release -- -D warnings
	cargo test --workspace
	python3 -I scripts/leak-gate.py --self-test > /dev/null
	python3 -I scripts/complexity.py > /dev/null

ui-test: build       ## Run every input-driver UI script (SPEC §11.4)
	@./scripts/ui-test-all.sh

complexity:          ## Cyclomatic complexity report (informational; fails over 15)
	python3 -I scripts/complexity.py

app: ghostty         ## Assemble target/Flaude.app (release, ad-hoc signed)
	./scripts/bundle.sh

icon:               ## Regenerate resources/AppIcon.icns (needs a python3 with PyObjC/Quartz)
	@python3 -c 'import Quartz' 2>/dev/null || { echo "make icon needs a python3 with PyObjC (Quartz); the committed resources/AppIcon.icns is used by 'make app' without it"; exit 1; }
	python3 scripts/make-icon.py target/AppIcon.iconset
	iconutil -c icns target/AppIcon.iconset -o resources/AppIcon.icns

bundle-check: app    ## Build the bundle, check it statically, and prove a failed build leaves the old one intact
	./scripts/check-bundle.sh target/Flaude.app
	./scripts/test-bundle.sh

dmg: app             ## Package target/Flaude.dmg (drag-to-Applications disk image)
	./scripts/make-dmg.sh

run: app             ## Build the app bundle and open it
	open target/Flaude.app

clean-ghostty:
	rm -rf vendor/.build/ghostty

install: app         ## Copy the release app to /Applications (the copy you use every day)
	./scripts/install.sh
