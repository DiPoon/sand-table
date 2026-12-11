package persist_test

import (
	"os"
	"path/filepath"
	"testing"

	"sandtable/server/internal/sim/simtest"
)

// TestWritePersistReference writes a small match directory (command log and
// snapshots) as the Go server writes it, for the Rust persist crate to check
// that it reads these files and writes the same bytes (docs/rust-plan.md
// section 6). It only runs when SANDTABLE_REFERENCE_DIR names the output
// directory; the files go to its persist/ directory:
//
//	SANDTABLE_REFERENCE_DIR=$PWD/../testdata/reference go test ./internal/persist -run TestWritePersistReference
//
// The match: simtest.Grid(12, 8, 3, 20), seed 42, script seed 7, rate 30,
// 100 ticks, a hash every 24 ticks, snapshots at ticks 48 and 96.
func TestWritePersistReference(t *testing.T) {
	dir := os.Getenv("SANDTABLE_REFERENCE_DIR")
	if dir == "" {
		t.Skip("SANDTABLE_REFERENCE_DIR is not set")
	}
	dir = filepath.Join(dir, "persist")
	if err := os.RemoveAll(dir); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	record(t, dir, simtest.Grid(12, 8, 3, 20), 100, []uint64{48, 96})
}
