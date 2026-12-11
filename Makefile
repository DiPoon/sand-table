# = (not :=): go runs only when a target uses GOBIN, so make build works without Go.
GOBIN = $(shell go env GOPATH)/bin
NODE_BIN := $(CURDIR)/client/node_modules/.bin

.PHONY: test test-go test-rust race bench bench-go bench-rust build client client-dev client-sync proto tools

# Both servers while the Rust rewrite is under way (docs/rust-plan.md §9).
test: test-go test-rust

# -count=1 runs the tests even if they passed before: Go would take that result
# from its cache after a change to data/, which is outside the server module.
test-go:
	cd server && go vet ./... && go test -count=1 ./...

# The same checks as CI's rust job: format, lints as errors, tests, docs with
# warnings as errors, and sim and view built for the browser.
test-rust:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	cargo test --workspace --locked
	RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked
	cargo build -p sim -p view --target wasm32-unknown-unknown --locked

race:
	cd server && go test -race -count=1 ./...

# Time per tick and the costs outside the tick.
bench: bench-go bench-rust

bench-go:
	cd server && go test ./internal/sim ./internal/view ./internal/mapgen -run '^$$' -bench . -benchtime 200x

bench-rust:
	cargo bench --workspace --locked

# Server binaries into bin/, and the web client into client/dist (served by sandtable-server at /).
# All four are Rust; the Go code under server/ is only the reference engine
# until R5 (docs/rust-plan.md section 8). Cargo builds into CARGO_TARGET_DIR
# when it is set, so the copy looks there too.
CARGO_TARGET_DIR ?= $(CURDIR)/target
EXE := $(if $(filter Windows_NT,$(OS)),.exe,)
RUST_BINS := sandtable-server sandtable-replay sandtable-cli sandtable-mapgen

build: client
	cargo build --release --locked -p server -p tools -p mapgen
	mkdir -p bin
	for b in $(RUST_BINS); do cp "$(CARGO_TARGET_DIR)/release/$$b$(EXE)" bin/; done

client/node_modules: client/package.json client/package-lock.json
	cd client && npm ci
	@touch $@

client: client/node_modules
	cd client && npm run build

# Vite dev server on http://127.0.0.1:5173. It forwards /ws and /api to
# sandtable-server on 8080, which must run next to it.
client-dev: client/node_modules
	cd client && npm run dev

# The client's store against a real server: the view made of 200 ticks of deltas
# must be the one a new connection gets. Run `make build` first; this starts the
# server itself, on 8093. With that port taken our server ends at once, and the
# test would play on the other one: kill -0 fails once our server is gone.
client-sync: client/node_modules
	cd server && { ../bin/sandtable-server --addr 127.0.0.1:8093 --in-memory & trap "kill $$!" EXIT; \
		sleep 1; kill -0 $$! && cd ../client && \
		SANDTABLE_WS=ws://127.0.0.1:8093/ws npx vitest run src/sync.integration.test.ts && kill -0 $$!; }

# Regenerate server/internal/pb, crates/proto/src/gen and client/src/gen from proto/. Generated code
# is committed, so this is only needed after changing the schema.
proto: client/node_modules
	PATH="$(GOBIN):$(NODE_BIN):$$PATH" buf lint
	PATH="$(GOBIN):$(NODE_BIN):$$PATH" buf generate

tools:
	go install github.com/bufbuild/buf/cmd/buf@v1.75.0
	go install google.golang.org/protobuf/cmd/protoc-gen-go@v1.36.12
	cargo install --locked protoc-gen-prost --version 0.5.0
