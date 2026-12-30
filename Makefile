NODE_BIN := $(CURDIR)/client/node_modules/.bin

.PHONY: perf perf-data test bench reference build client client-dev client-sync staff-wasm proto tools

# The same checks as CI's rust job: format, lints as errors, tests, docs with
# warnings as errors, and the crates of the browser built for it.
test:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	cargo test --workspace --locked
	RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked
	cargo build -p sim -p view -p staff -p opponent -p staff-client --target wasm32-unknown-unknown --locked

# Time per tick and the costs outside the tick (docs/rust-guide.md section 5).
bench:
	cargo bench --workspace --locked

# Write testdata/reference again with the Rust engine: the runs, the views and
# the match directory. Only for a day the rules or the file formats change on
# purpose; `make test` checks that the committed files are what this writes.
# The writing tests are #[ignore]d, so a plain `cargo test` never runs them.
reference:
	cargo test --workspace --locked write_reference_ -- --ignored

# Server binaries into bin/, and the web client into client/dist (served by sandtable-server at /).
# Run them from the repository root: their default paths are data, client/dist and var.
# Cargo builds into CARGO_TARGET_DIR when it is set, so the copy looks there too.
# A server that still runs from bin/ goes on with its old file, which cannot be written over: the
# new one takes its name. If that fails, so does the build.
CARGO_TARGET_DIR ?= $(CURDIR)/target
EXE := $(if $(filter Windows_NT,$(OS)),.exe,)
RUST_BINS := sandtable-server sandtable-replay sandtable-cli sandtable-mapgen

build: client
	cargo build --release --locked -p server -p tools -p mapgen
	mkdir -p bin
	set -e; for b in $(RUST_BINS:=$(EXE)); do \
		cp "$(CARGO_TARGET_DIR)/release/$$b" "bin/$$b.new"; mv -f "bin/$$b.new" "bin/$$b"; done

client/node_modules: client/package.json client/package-lock.json
	cd client && npm ci
	@touch $@

client: client/node_modules
	cd client && npm run build

# The staff (docs/operations.md) for the browser. Not committed: `npm test` in client/ builds it.
STAFF_WASM := client/src/staff.wasm

staff-wasm:
	cargo build --release --locked -p staff-client --target wasm32-unknown-unknown
	cp "$(CARGO_TARGET_DIR)/wasm32-unknown-unknown/release/staff_client.wasm" $(STAFF_WASM)

# Vite dev server on http://127.0.0.1:5173. It forwards /ws and /api to
# sandtable-server on 8080, which must run next to it.
client-dev: client/node_modules
	cd client && npm run dev

# The client's store against a real server: the view made of 200 ticks of deltas
# must be the one a new connection gets. Run `make build` first; this starts the
# server itself, on 8093, or on the third port from E2E_PORT_BASE on. With that port taken our server ends at once, and the
# test would play on the other one: kill -0 fails once our server is gone.
client-sync: client/node_modules
	@case "$${E2E_PORT_BASE:-8091}" in [1-9][0-9][0-9][0-9] | [1-6][0-9][0-9][0-9][0-9]) ;; \
		*) echo "E2E_PORT_BASE is no port to start from: $$E2E_PORT_BASE" >&2; exit 2 ;; esac
	port=$$(($${E2E_PORT_BASE:-8091} + 2)); \
	{ bin/sandtable-server --addr 127.0.0.1:$$port --in-memory --seed 42 & trap "kill $$!" EXIT; \
		sleep 1; kill -0 $$! && cd client && \
		SANDTABLE_WS=ws://127.0.0.1:$$port/ws npx vitest run src/sync.integration.test.ts && kill -0 $$!; }

# Where the time goes early, halfway and late in a match (docs/late-game.md): the server's part of a
# tick, then the page and the staff in a browser. Run `make build` first, on a machine that does
# nothing else: about half an hour. PERF_SIZES, PERF_ORDERS and PERF_SCENES pick a part of it.
PERF_SIZES ?= early,middle,late
PERF_DATA ?= $(CURDIR)/var/perf
export PERF_SIZES PERF_DATA

perf-data:
	cargo build --release --locked -p data --example late
	"$(CARGO_TARGET_DIR)/release/examples/late" "$(PERF_DATA)" early 0 0
	"$(CARGO_TARGET_DIR)/release/examples/late" "$(PERF_DATA)" middle 350 400
	"$(CARGO_TARGET_DIR)/release/examples/late" "$(PERF_DATA)" late 800 1000

perf: client/node_modules perf-data
	cargo build --release --locked -p server --example late_tick
	set -e; for s in $$(echo "$$PERF_SIZES" | tr , ' '); do \
		"$(CARGO_TARGET_DIR)/release/examples/late_tick" "$(PERF_DATA)" $$s; done
	cd client && npx playwright test -c playwright.perf.config.ts

# Regenerate crates/proto/src/gen and client/src/gen from proto/. Generated code
# is committed, so this is only needed after changing the schema. buf and
# protoc-gen-es come with the client's npm packages; protoc-gen-prost is
# installed by `make tools`.
proto: client/node_modules
	PATH="$(NODE_BIN):$$PATH" buf lint
	PATH="$(NODE_BIN):$$PATH" buf generate

tools:
	cargo install --locked protoc-gen-prost --version 0.5.0
