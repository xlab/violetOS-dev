# VioletOS on the web
#
#   make init     clone the vendored checkouts, build WraithTerm, install packages (once)
#   make source   copy the phone's image out of the installed Violet Agent.app
#   make all      build TinyARM, the phone's shell and the pack
#   make dev      http://127.0.0.1:7780
#   make test     type check, unit tests, and the shell on a native boot

SHELL := /usr/bin/env bash
.DEFAULT_GOAL := help

TINYARM_DIR    ?= $(CURDIR)/vendor/tinyarm
TINYARM_REF    ?= f/virt
WRAITHTERM_REF ?= 0fd4617
VIOLETOS_TREE  ?= $(CURDIR)/VioletOS
# Where `make source` takes qemu64.bin, qemu64.json, initfs.cpio and their manifest from.
EMULATOR_DIR   ?= /Applications/Violet Agent.app/Contents/Resources/Emulator
DEV_PORT       ?= 7780
ZIG            ?= $(shell [ -x /opt/zig-0.17.0/zig ] && echo /opt/zig-0.17.0/zig || echo zig)
STATE          ?= $(TMPDIR)violetos-native
export TINYARM_DIR VIOLETOS_TREE DEV_PORT ZIG

.PHONY: help init source all tinyarm vsh pack install dev build preview
.PHONY: test typecheck test-web test-vsh test-pack test-shell native clean

help: ## Show this list
	@awk -F':.*## ' '/^[a-z-]+:.*## /{printf "  make %-11s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

init: ## Clone TinyARM, WraithTerm and VioletOS where they are missing, build WraithTerm, install packages
	@[ -d "$(TINYARM_DIR)" ] || git clone -b $(TINYARM_REF) git@trylle.com:xlab/tinyarm.git "$(TINYARM_DIR)"
	@[ -d vendor/wraithterm ] || { git clone git@trylle.com:trylle/wraithterm-vibeduo.git vendor/wraithterm && git -C vendor/wraithterm checkout -q $(WRAITHTERM_REF); }
	@[ -d VioletOS ] || git clone https://github.com/Immortal-Protocols/VioletOS.git VioletOS
	@[ -f vendor/wraithterm/packages/wraith/dist/index.js ] || (cd vendor/wraithterm && npm ci --no-audit --no-fund && npm run build:sdk)  # install copies what is built
	$(MAKE) install

source: ## Copy the phone's image out of Violet Agent.app (EMULATOR_DIR)
	@mkdir -p packs/source/app-bundle
	rm -f packs/source/app-bundle/*  # packs/violetos hard-links the old files
	cp "$(EMULATOR_DIR)/manifest.json" packs/source/app-bundle/app-manifest.json
	cp "$(EMULATOR_DIR)"/image/{qemu64.bin,qemu64.json,initfs.cpio} packs/source/app-bundle/

all: tinyarm pack ## Build everything the page loads

tinyarm: ## Build TinyARM for the browser into webapp/public/vm
	scripts/build-tinyarm.sh

vsh: ## Build the phone's shell, phone/vsh
	scripts/build-vsh.sh

pack: vsh ## Put the shell into the image: packs/violetos
	node scripts/pack.mjs

install:
	cd webapp && pnpm install --frozen-lockfile

dev: ## Serve the app with hot reload on DEV_PORT
	cd webapp && pnpm dev

build: ## Build the static site into webapp/dist (packs are served beside it)
	cd webapp && pnpm typecheck && pnpm build

preview: build ## Serve the built site
	cd webapp && pnpm preview

test: typecheck test-web test-vsh test-pack test-shell ## Every check (test-shell boots the phone)

typecheck:
	cd webapp && pnpm typecheck

test-web:
	cd webapp && pnpm test

test-vsh:
	cd phone/vsh && cargo test --quiet

test-pack:
	node --test scripts/pack-shell.test.mjs

test-shell: $(TINYARM_DIR)/zig-out/bin/tinyarm
	scripts/test-shell.py --state "$(STATE)"

# Always run: make does not know TinyARM's sources, and zig builds only what changed.
.PHONY: $(TINYARM_DIR)/zig-out/bin/tinyarm
$(TINYARM_DIR)/zig-out/bin/tinyarm:
	cd "$(TINYARM_DIR)" && "$(ZIG)" build -Doptimize=ReleaseFast

native: $(TINYARM_DIR)/zig-out/bin/tinyarm ## Boot the phone without a browser: make native ARGS='--shot home.png'
	scripts/native.py --state "$(STATE)" $(ARGS)

clean: ## Remove what was built here (not packs/source, not the checkouts)
	rm -rf webapp/dist packs/violetos phone/vsh/target
