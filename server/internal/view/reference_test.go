package view_test

import (
	"bufio"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"sandtable/server/internal/gamedata"
	"sandtable/server/internal/sim"
	"sandtable/server/internal/sim/simtest"
	"sandtable/server/internal/view"
)

// TestWriteViewReference writes the view reference the Rust view crate is
// checked against (docs/rust-plan.md section 6, R2). It plays the same runs
// as sim's TestWriteReference and, for every faction, records a hash of the
// delta of every tick and of the whole view every 100 ticks. It only runs when
// SANDTABLE_REFERENCE_DIR names the output directory (the views/ directory
// under it is written):
//
//	SANDTABLE_REFERENCE_DIR=$PWD/../testdata/reference go test ./internal/view -run TestWriteViewReference
//
// File format, one line per item, fields separated by single spaces:
//
//	world <name>                  as in the sim reference
//	data <hex>                    sim.HashWorld of the world
//	run <seed> <script seed> <rate> <ticks>
//	factions <n>
//	view <tick> <h1> … <hn>       per faction: hash of the text of its whole view (tick 0, then every 100 ticks)
//	delta <tick> <h1> … <hn>      per faction: hash of the text of its delta into that tick
//
// A hash is the first 8 bytes of the SHA-256 of the text, in hex. The text is
// what viewText and deltaText write below; the Rust test writes the same text.
func TestWriteViewReference(t *testing.T) {
	dir := os.Getenv("SANDTABLE_REFERENCE_DIR")
	if dir == "" {
		t.Skip("SANDTABLE_REFERENCE_DIR is not set")
	}
	dir = filepath.Join(dir, "views")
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
			writeViewRun(t, filepath.Join(dir, name), wd.file, wd.w, r.seed, r.script, r.rate, 1500)
		}
	}
}

// mixedGrid is the same world as in sim's reference_test.go.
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

func b01(b bool) int {
	if b {
		return 1
	}
	return 0
}

func provinceLine(b *strings.Builder, id int, p view.Province) {
	fmt.Fprintf(b, "p %d %d %d %d\n", id, p.Controller, b01(p.Visible), b01(p.InBattle))
}

func divisionLine(b *strings.Builder, d *view.Division) {
	fmt.Fprintf(b, "d %d f%d t%d @%d s%d o%d r%d", d.ID, d.Faction, d.Type, d.Province, d.Strength, d.Org, b01(d.Retreating))
	if d.Own {
		fmt.Fprintf(b, " own g%d u%d path", d.Progress, d.Supply)
		for i, p := range d.Path {
			if i > 0 {
				b.WriteByte(',')
			}
			fmt.Fprintf(b, "%d", p)
		}
	}
	fmt.Fprintf(b, " name=%s\n", d.Name)
}

func viewText(v *view.View) string {
	var b strings.Builder
	fmt.Fprintf(&b, "tick %d\n", v.Tick)
	for i, p := range v.Provinces {
		provinceLine(&b, i, p)
	}
	for i := range v.Divisions {
		divisionLine(&b, &v.Divisions[i])
	}
	return b.String()
}

func deltaText(d *view.Delta) string {
	var b strings.Builder
	fmt.Fprintf(&b, "tick %d\n", d.Tick)
	for _, p := range d.Provinces {
		provinceLine(&b, int(p.ID), p.Province)
	}
	for i := range d.Divisions {
		divisionLine(&b, &d.Divisions[i])
	}
	for _, r := range d.Removed {
		reason := "out_of_sight"
		if r.Destroyed {
			reason = "destroyed"
		}
		fmt.Fprintf(&b, "x %d %s\n", r.ID, reason)
	}
	return b.String()
}

func shortHash(text string) string {
	h := sha256.Sum256([]byte(text))
	return hex.EncodeToString(h[:8])
}

func writeViewRun(t *testing.T, path, world string, w *sim.World, seed, script, rate uint64, ticks int) {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	out := bufio.NewWriter(f)
	dh := sim.HashWorld(w)
	nf := len(w.Factions) - 1
	fmt.Fprintf(out, "world %s\ndata %s\nrun %d %d %d %d\nfactions %d\n", world, hex.EncodeToString(dh[:]), seed, script, rate, ticks, nf)
	e := sim.NewEngine(w)
	s := e.NewState(seed)
	last := make([]*view.View, nf+1)
	fmt.Fprintf(out, "view 0")
	for f := 1; f <= nf; f++ {
		last[f] = view.Build(w, s, sim.FactionID(f))
		fmt.Fprintf(out, " %s", shortHash(viewText(last[f])))
	}
	fmt.Fprintln(out)
	sc := simtest.NewScript(w, script)
	for i := 0; i < ticks; i++ {
		res := e.Step(s, sc.Commands(s, rate))
		fmt.Fprintf(out, "delta %d", s.Tick)
		for f := 1; f <= nf; f++ {
			cur := view.Build(w, s, sim.FactionID(f))
			fmt.Fprintf(out, " %s", shortHash(deltaText(view.Diff(last[f], cur, res.Deaths))))
			last[f] = cur
		}
		fmt.Fprintln(out)
		if s.Tick%100 == 0 {
			fmt.Fprintf(out, "view %d", s.Tick)
			for f := 1; f <= nf; f++ {
				fmt.Fprintf(out, " %s", shortHash(viewText(last[f])))
			}
			fmt.Fprintln(out)
		}
	}
	if err := out.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}
