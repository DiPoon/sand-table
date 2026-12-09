package sim_test

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"sandtable/server/internal/gamedata"
	"sandtable/server/internal/sim"
	"sandtable/server/internal/sim/simtest"
)

// TestWriteReference writes the reference runs the Rust engine is checked
// against (docs/rust-plan.md section 6): for each world and each
// (seed, script seed, rate), the commands, rejections, deaths and state hash
// of every tick. It only runs when SANDTABLE_REFERENCE_DIR names the output
// directory:
//
//	SANDTABLE_REFERENCE_DIR=$PWD/../testdata/reference go test ./internal/sim -run TestWriteReference
//
// File format, one line per item, fields separated by single spaces:
//
//	world <scenario>              the world: a scenario under data/, grid-12x8-3-20 or grid-mixed-12x8-3-20
//	data <hex>                    sim.HashWorld of the world
//	run <seed> <script seed> <rate> <ticks>
//	initial <hex>                 hash of the initial state
//	tick <n> <hex>                state hash after the step of tick n, then on the same line:
//	  c=<faction>:<kind>:<division>:<dest>   each command given to that step, in order
//	  r=<index>:<reason>                     each rejection of that step
//	  d=<division>@<province>                each death of that step
func TestWriteReference(t *testing.T) {
	dir := os.Getenv("SANDTABLE_REFERENCE_DIR")
	if dir == "" {
		t.Skip("SANDTABLE_REFERENCE_DIR is not set")
	}
	type run struct{ seed, script, rate uint64 }
	runs := []run{{42, 7, 30}, {1, 11, 60}, {9001, 3, 10}}
	worlds := []struct {
		file string
		w    *sim.World
	}{
		{"sample", loadScenario(t, "sample")},
		{"generated", loadScenario(t, "generated")},
		{"grid-12x8-3-20", simtest.Grid(12, 8, 3, 20)},
		{"grid-mixed-12x8-3-20", mixedGrid()},
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, wd := range worlds {
		for _, r := range runs {
			name := fmt.Sprintf("%s-%d-%d-%d.txt", wd.file, r.seed, r.script, r.rate)
			writeRun(t, filepath.Join(dir, name), wd.file, wd.w, r.seed, r.script, r.rate, 1500)
		}
	}
}

// mixedGrid is simtest.Grid(12, 8, 3, 20) with units of three widths (20, 50,
// 10) placed in turn, so that filling a front line has to skip a division that
// does not fit and look at the next one. The committed data has only width 20.
func mixedGrid() *sim.World {
	w := simtest.Grid(12, 8, 3, 20)
	w.Scenario = "grid-mixed-12x8"
	w.UnitTypes = append(w.UnitTypes,
		sim.UnitType{Key: "heavy", Name: "Heavy", MaxStrength: 8000, MaxOrg: 900,
			Attack: 90, Defense: 150, Speed: 3, OrgRecovery: 9, Width: 50, ReinforceChance: 300},
		sim.UnitType{Key: "light", Name: "Light", MaxStrength: 4000, MaxOrg: 700,
			Attack: 40, Defense: 100, Speed: 6, OrgRecovery: 12, Width: 10, ReinforceChance: 500},
	)
	for i := range w.InitDivisions {
		w.InitDivisions[i].Type = sim.UnitTypeID(i % 3)
	}
	return w
}

func loadScenario(t *testing.T, name string) *sim.World {
	t.Helper()
	w, err := gamedata.Load("../../../data", name)
	if err != nil {
		t.Fatal(err)
	}
	return w
}

func writeRun(t *testing.T, path, world string, w *sim.World, seed, script, rate uint64, ticks int) {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	out := bufio.NewWriter(f)
	dh := sim.HashWorld(w)
	fmt.Fprintf(out, "world %s\ndata %s\nrun %d %d %d %d\n", world, hex.EncodeToString(dh[:]), seed, script, rate, ticks)
	e := sim.NewEngine(w)
	s := e.NewState(seed)
	h := sim.HashState(s)
	fmt.Fprintf(out, "initial %s\n", hex.EncodeToString(h[:]))
	sc := simtest.NewScript(w, script)
	for i := 0; i < ticks; i++ {
		cmds := sc.Commands(s, rate)
		res := e.Step(s, cmds)
		h := sim.HashState(s)
		fmt.Fprintf(out, "tick %d %s", s.Tick, hex.EncodeToString(h[:]))
		for _, c := range cmds {
			fmt.Fprintf(out, " c=%d:%d:%d:%d", c.Faction, c.Kind, c.Division, c.Dest)
		}
		for _, r := range res.Rejections {
			fmt.Fprintf(out, " r=%d:%d", r.Index, r.Reason)
		}
		for _, d := range res.Deaths {
			fmt.Fprintf(out, " d=%d@%d", d.ID, d.Loc)
		}
		fmt.Fprintln(out)
	}
	if err := out.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}
