# VioletOS on the web
#
#   make init     fetch the submodules, build WraithTerm, install packages (once)
#   make image    build the phone's image from VioletOS's sources (needs Docker)
#   make tools    build the programs that go beside the shell (needs Docker)
#   make all      build TinyARM, the phone's shell and the pack
#   make dev      http://127.0.0.1:7780
#   make test     type check, unit tests, and the shell on a native boot

SHELL := /usr/bin/env bash
.DEFAULT_GOAL := help

TINYARM_DIR    ?= $(CURDIR)/vendor/tinyarm
VIOLETOS_TREE  ?= $(CURDIR)/VioletOS
# Where `make source` takes the image from.
EMULATOR_DIR   ?= /Applications/Violet Agent.app/Contents/Resources/Emulator
DEV_PORT       ?= 7780
TUNNEL_PORT    ?= 7781
ZIG            ?= $(shell [ -x /opt/zig-0.17.0/zig ] && echo /opt/zig-0.17.0/zig || echo zig)
STATE          ?= $(TMPDIR)violetos-native
export TINYARM_DIR VIOLETOS_TREE DEV_PORT ZIG

.PHONY: help init wraithterm image source tools all tinyarm vsh pack install dev build preview deploy-site
.PHONY: test typecheck test-web test-vsh test-pack test-shell native clean
.PHONY: tunnel install-worker test-tunnel test-worker

help: ## Show this list
	@awk -F':.*## ' '/^[a-z-]+:.*## /{printf "  make %-11s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

init: ## Fetch the submodules that are missing, build WraithTerm, install packages
	@for module in vendor/tinyarm vendor/wraithterm VioletOS; do [ -e $$module/.git ] || git submodule update --init $$module; done
	$(MAKE) wraithterm install

wraithterm:  # `install` copies what this builds
	@[ -f vendor/wraithterm/packages/wraith/dist/index.js ] || (cd vendor/wraithterm && npm ci --ignore-scripts --no-audit --no-fund && npm run build:sdk)

image: ## Build the phone's image from VIOLETOS_TREE in Docker: packs/source/built
	scripts/build-image.sh

source: ## Shortcut without Docker: the image of the installed Violet Agent.app, used while packs/source/built is missing
	@mkdir -p packs/source/app-bundle
	rm -f packs/source/app-bundle/*  # packs/violetos hard-links the old files
	python3 image/finish.py --app "$(EMULATOR_DIR)" packs/source/app-bundle

tools: ## Build the programs of phone/tools in Docker: packs/tools (TOOLS='fx' for one)
	scripts/builder-image.sh --run scripts/build-tools.sh $(TOOLS)

all: tinyarm pack ## Build everything the page loads

tinyarm: ## Build TinyARM for the browser into webapp/public/vm
	scripts/build-tinyarm.sh

vsh: ## Build the phone's shell, phone/vsh
	scripts/build-vsh.sh

pack: vsh ## Put the shell and the tools into the image: packs/violetos
	node scripts/pack.mjs

install:
	cd webapp && pnpm install --frozen-lockfile

dev: ## Serve the app with hot reload on DEV_PORT
	cd webapp && pnpm dev

tunnel: ## Run the phone's network here, for make dev VITE_TUNNEL_URL=ws://127.0.0.1:7781/tcp
	cd tunnel && LISTEN=127.0.0.1:$(TUNNEL_PORT) DEV_ORIGINS=http://127.0.0.1:$(DEV_PORT),http://localhost:$(DEV_PORT) go run .

build: ## Build the static site into webapp/dist (packs are served beside it)
	cd webapp && pnpm typecheck && pnpm build

preview: build ## Serve the built site
	cd webapp && pnpm preview

deploy-site: ## Put webapp/dist on Cloudflare Pages (CLOUDFLARE_ACCOUNT_ID, CLOUDFLARE_API_TOKEN)
	cd webapp && wrangler pages deploy --project-name violetos --branch main --commit-dirty=true

test: typecheck test-web test-vsh test-pack test-tunnel test-worker test-shell ## Every check (test-shell boots the phone)

typecheck:
	cd webapp && pnpm typecheck

test-web:
	cd webapp && pnpm test

test-vsh:
	cd phone/vsh && cargo test --quiet

test-pack:
	node --test scripts/pack-shell.test.mjs

test-tunnel:  # the TCP half of the network, with the race detector
	cd tunnel && go vet ./... && go test -race ./...

test-worker: install-worker  # its Cloudflare half
	cd worker && pnpm typecheck && pnpm test

install-worker:
	cd worker && pnpm install --frozen-lockfile

test-shell: $(TINYARM_DIR)/zig-out/bin/tinyarm
	scripts/test-shell.py --state "$(STATE)"

# Always run: make does not know TinyARM's sources, and zig builds only what changed.
.PHONY: $(TINYARM_DIR)/zig-out/bin/tinyarm
$(TINYARM_DIR)/zig-out/bin/tinyarm:
	cd "$(TINYARM_DIR)" && "$(ZIG)" build -Doptimize=ReleaseFast

native: $(TINYARM_DIR)/zig-out/bin/tinyarm ## Boot the phone without a browser: make native ARGS='--shot home.png'
	scripts/native.py --state "$(STATE)" $(ARGS)

clean: ## Remove what was built here (not packs/source and packs/tools, not the checkouts)
	rm -rf webapp/dist packs/violetos phone/vsh/target
