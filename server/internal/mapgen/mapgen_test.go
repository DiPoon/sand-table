package mapgen

import (
	"bytes"
	"errors"
	"fmt"
	"math"
	"math/rand/v2"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"

	"sandtable/server/internal/gamedata"
	"sandtable/server/internal/sim"
	"sandtable/server/internal/sim/simtest"
	"sandtable/server/internal/view"

	"go.yaml.in/yaml/v3"
)

// withRules fills in the rules of the real data directory.
func withRules(t testing.TB, o Options) Options {
	t.Helper()
	r, err := ReadRules("../../../data")
	if err != nil {
		t.Fatal(err)
	}
	o.Rules = r
	return o
}

// must stops the test on a setup error, so that it shows instead of a later, confusing failure.
func must(t testing.TB, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

// The header names the data directory unless it is the default, however
// spelled; Write refuses one that the header, a YAML comment line, cannot hold.
func TestHeaderDataDirectory(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60}))
	must(t, err)
	for _, dir := range []string{DefaultData, "../data/", "./../data", filepath.FromSlash(DefaultData)} {
		if h := m.header(dir); strings.Contains(h, "-data") {
			t.Errorf("%q: %q", dir, h)
		}
	}
	for dir, want := range map[string]string{
		filepath.FromSlash("/tmp/x"):  filepath.FromSlash("/tmp/x"),
		filepath.FromSlash("/tmp/x/"): filepath.FromSlash("/tmp/x"), // as Write writes there
		"":                            ".",
	} {
		if h := m.header(dir); !strings.Contains(h, " -data "+want+"\n") {
			t.Errorf("%q: header %q", dir, h)
		}
	}
	// A UNC share's root, which Clean leaves with its separator, goes without.
	for dir, want := range map[string]string{`\\srv\my share\`: `'\\srv\my share'`, `\\srv\share\`: `\\srv\share`} {
		if runtime.GOOS != "windows" {
			break
		}
		if h := m.header(dir); !strings.Contains(h, " -data "+want+"\n") {
			t.Errorf("%q: header %q", dir, h)
		}
	}
	for _, bad := range []string{"\n", "\r", "\u0085", "\u2028", "\u2029", "\v", "\x7f", "\ufffe", "\xff"} {
		dir := filepath.Join(t.TempDir(), "a"+bad+"b")
		if err := m.Write(dir); err == nil {
			t.Errorf("%q: written", dir)
		}
		if _, err := os.Stat(dir); err == nil {
			t.Errorf("%q: created", dir)
		}
	}
	// A tab stays inside the line: the server reads the files. (Windows allows
	// no control characters in file names at all.)
	if runtime.GOOS != "windows" {
		loadIn(t, m, filepath.Join(t.TempDir(), "a\tb"))
	}
}

// breaksComment refuses exactly what yaml.v3 cannot read inside one comment
// line: checked for every character of the basic plane and a few above it.
func TestBreaksCommentMatchesYAML(t *testing.T) {
	runes := []rune{0x10000, 0x1fffe, 0x10fffd, 0x10ffff}
	for r := rune(0); r <= 0xffff; r++ {
		if r < 0xd800 || r > 0xdfff { // surrogates are not UTF-8
			runes = append(runes, r)
		}
	}
	for _, r := range runes {
		var v map[string]any
		err := yaml.Unmarshal([]byte("# a"+string(r)+"b: 2\nx: 1\n"), &v)
		if breaks := err != nil || len(v) != 1; breaksComment(r) != breaks {
			t.Errorf("U+%04X: breaksComment %v, but yaml.v3 gives %v, %v", r, breaksComment(r), v, err)
		}
	}
}

// Every faction starts with as many infantry, even on a border of fewer
// provinces than that.
func TestEveryFactionStartsWithAsManyInfantry(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 400, Factions: 8}))
	must(t, err)
	infantry := make([]int, len(m.Factions))
	for _, d := range m.Divisions {
		if d.Type == "infantry" {
			infantry[d.Faction]++
		}
	}
	for f, n := range infantry {
		if n != divisionsEach {
			t.Errorf("faction %d starts with %d infantry, want %d", f, n, divisionsEach)
		}
	}
}

func TestSameSeedSameFiles(t *testing.T) {
	a, err := Generate(withRules(t, Options{Seed: 7, Land: 300}))
	if err != nil {
		t.Fatal(err)
	}
	b, err := Generate(withRules(t, Options{Seed: 7, Land: 300}))
	must(t, err)
	if !bytes.Equal(a.MapYAML(DefaultData), b.MapYAML(DefaultData)) || !bytes.Equal(a.ScenarioYAML(DefaultData), b.ScenarioYAML(DefaultData)) {
		t.Fatal("the same seed gave different files")
	}
	c, err := Generate(withRules(t, Options{Seed: 8, Land: 300}))
	must(t, err)
	if bytes.Equal(a.MapYAML(DefaultData), c.MapYAML(DefaultData)) {
		t.Fatal("a different seed gave the same map")
	}
}

// load writes the generated map next to the real rules and units and loads it like the server does.
func load(t testing.TB, m *Map) *sim.World {
	t.Helper()
	return loadIn(t, m, t.TempDir())
}

// loadIn is load with the data directory given.
func loadIn(t testing.TB, m *Map, dir string) *sim.World {
	t.Helper()
	for _, sub := range []string{"maps", "scenarios"} {
		must(t, os.MkdirAll(filepath.Join(dir, sub), 0o755))
	}
	for _, f := range []string{"rules.yaml", "units.yaml"} {
		data, err := os.ReadFile(filepath.Join("../../../data", f))
		if err != nil {
			t.Fatal(err)
		}
		must(t, os.WriteFile(filepath.Join(dir, f), data, 0o644))
	}
	if err := m.Write(dir); err != nil {
		t.Fatal(err)
	}
	w, err := gamedata.Load(dir, m.Opt.Name)
	if err != nil {
		t.Fatal(err)
	}
	return w
}

// connected reports whether the provinces where in is true form one piece.
func connected(w *sim.World, in func(sim.ProvinceID) bool) bool {
	start, total := sim.NoProvince, 0
	for p := range w.Provinces {
		if in(sim.ProvinceID(p)) {
			total++
			if start == sim.NoProvince {
				start = sim.ProvinceID(p)
			}
		}
	}
	if total == 0 {
		return true // nothing to connect; callers check sizes separately
	}
	seen := map[sim.ProvinceID]bool{start: true}
	for queue := []sim.ProvinceID{start}; len(queue) > 0; queue = queue[1:] {
		for _, e := range w.Provinces[queue[0]].Adj {
			if !seen[e.To] && in(e.To) {
				seen[e.To] = true
				queue = append(queue, e.To)
			}
		}
	}
	return len(seen) == total
}

func TestGeneratedMapIsPlayable(t *testing.T) {
	// The most factions too: shares by the nearest capital alone drift apart as factions multiply.
	for _, opt := range []Options{{Seed: 1}, {Seed: 2, Land: 300, Factions: 3}, {Seed: 4, Land: 400, Factions: 5}, {Seed: 1, Factions: 8}} {
		m, err := Generate(withRules(t, opt))
		if err != nil {
			t.Fatal(err)
		}
		w := load(t, m)
		passable := func(p sim.ProvinceID) bool { return w.Terrains[w.Provinces[p].Terrain].Passable }

		land, rivers, rails, hubs, vp := 0, 0, 0, 0, int32(0)
		for p := range w.Provinces {
			pr := &w.Provinces[p]
			if !passable(sim.ProvinceID(p)) {
				if len(pr.Adj) > 0 || pr.Region != sim.NoRegion {
					t.Fatalf("water province %s has edges or a state", pr.Key)
				}
				continue
			}
			land++
			if pr.Region == sim.NoRegion || w.InitControl[p] == sim.NoFaction {
				t.Fatalf("land province %s has no state or no controller", pr.Key)
			}
			if pr.Hub {
				hubs++
			}
			vp += pr.VP
			for _, e := range pr.Adj {
				if e.River > 0 {
					rivers++
				}
				if e.Rail > 0 {
					rails++
				}
			}
		}
		if land < m.Opt.Land*9/10 {
			t.Errorf("%d land provinces, asked for %d", land, m.Opt.Land)
		}
		if !connected(w, passable) {
			t.Fatal("the land is not one piece")
		}
		nf := len(w.Factions) - 1
		for f := 1; f <= nf; f++ {
			own := func(p sim.ProvinceID) bool { return w.InitControl[p] == sim.FactionID(f) }
			n := 0
			for p := range w.Provinces {
				if own(sim.ProvinceID(p)) {
					n++
				}
			}
			if !connected(w, own) {
				t.Errorf("faction %d is not one piece", f)
			}
			if share := float64(n) / float64(land) * float64(nf); share < balanceLow || share > balanceHigh {
				t.Errorf("seed %d, %d factions: faction %d holds %.2f of a fair share of the land", opt.Seed, nf, f, share)
			}
			if c := w.Factions[f].Capital; !w.Factions[f].HasCapital || w.Provinces[c].VP < 10 || !w.Provinces[c].Hub {
				t.Errorf("faction %d: capital missing, small or without a hub", f)
			}
		}
		if rivers == 0 || rails == 0 || hubs < nf || vp == 0 {
			t.Errorf("rivers %d, railway edge ends %d, hubs %d, victory points %d", rivers/2, rails, hubs, vp)
		}
		// Hubs stay a minority: a few per faction, not one in every corner.
		if hubs > land/8 {
			t.Errorf("%d hubs for %d land provinces", hubs, land)
		}

		// The match runs on it.
		e := sim.NewEngine(w)
		s := e.NewState(1)
		sc := simtest.NewScript(w, 3)
		for i := 0; i < 300; i++ {
			e.Step(s, sc.Commands(s, 20))
		}
		if len(s.Divisions) == 0 {
			t.Fatal("no divisions left")
		}
		t.Logf("seed %d: %d provinces, %d land, %d states, %d hubs, %d river borders, %d divisions after 300 ticks",
			opt.Seed, len(w.Provinces), land, len(w.Regions)-1, hubs, rivers/2, len(s.Divisions))
	}
}

// One tick of the simulation, and the views of every faction, on the default generated map.
func BenchmarkTickOnGeneratedMap(b *testing.B) {
	m, err := Generate(withRules(b, Options{Seed: 1}))
	if err != nil {
		b.Fatal(err)
	}
	w := load(b, m)
	e := sim.NewEngine(w)
	s := e.NewState(1)
	sc := simtest.NewScript(w, 3)
	for i := 0; i < 50; i++ {
		e.Step(s, sc.Commands(s, 20))
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		res := e.Step(s, sc.Commands(s, 20))
		for f := 1; f < len(w.Factions); f++ {
			cur := view.Build(w, s, sim.FactionID(f))
			_ = view.Diff(cur, cur, res.Deaths)
		}
	}
}

// The committed generated map, with the rules as they are now, supplies every
// land province of its controller from the start. Hubs are placed from the
// rules; this catches a rule change that was not followed by regenerating.
func TestCommittedMapIsSupplied(t *testing.T) {
	w, err := gamedata.Load("../../../data", "generated")
	if err != nil {
		t.Fatal(err)
	}
	e := sim.NewEngine(w)
	s := e.NewState(1)
	worst := int32(1000)
	for p := range w.Provinces {
		f := w.InitControl[p]
		if f == sim.NoFaction {
			continue
		}
		lv := e.SupplyLevel(s, f, sim.ProvinceID(p))
		if lv <= 0 {
			t.Errorf("%s has no supply for its controller at the start; regenerate the map after changing rules.yaml", w.Provinces[p].Key)
		}
		worst = min(worst, lv)
	}
	t.Logf("lowest supply at the start: %d‰", worst)
}

func TestNamesAndRules(t *testing.T) {
	for _, name := range []string{"../x", "Sample", "a/b", ""} {
		if name == "" {
			continue // the default name
		}
		if _, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: name})); err == nil {
			t.Errorf("name %q was accepted", name)
		}
	}
	if _, err := Generate(Options{Seed: 1, Land: 60}); err == nil {
		t.Error("generating without rules worked")
	}
	noArmor := withRules(t, Options{Seed: 1, Land: 60})
	noArmor.Rules.UnitTypes = map[string]bool{"infantry": true, "tank": true}
	if _, err := Generate(noArmor); err == nil {
		t.Error("generating with units.yaml lacking armor worked")
	}
}

func TestWriteKeepsHandWrittenFiles(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "mine"}))
	if err != nil {
		t.Fatal(err)
	}
	// A data directory without maps/ and scenarios/ yet.
	dir := t.TempDir()
	if err := m.Write(dir); err != nil {
		t.Fatal(err)
	}
	// Writing again over its own files is fine.
	if err := m.Write(dir); err != nil {
		t.Fatal(err)
	}
	// A hand-written scenario of that name stops it, before the map is touched.
	hand := []byte("map: mine\nfactions: []\n")
	must(t, os.WriteFile(filepath.Join(dir, "scenarios", "mine.yaml"), hand, 0o644))
	must(t, os.WriteFile(filepath.Join(dir, "maps", "mine.yaml"), []byte(generatedMark+" earlier\n"), 0o644))
	if err := m.Write(dir); err == nil {
		t.Fatal("overwrote a hand-written scenario")
	}
	if got, _ := os.ReadFile(filepath.Join(dir, "maps", "mine.yaml")); string(got) != generatedMark+" earlier\n" {
		t.Fatal("wrote the map before refusing the scenario")
	}
	// Nor is anything made: not even maps/ where there is none yet.
	bare := t.TempDir()
	must(t, os.MkdirAll(filepath.Join(bare, "scenarios"), 0o755))
	must(t, os.WriteFile(filepath.Join(bare, "scenarios", "mine.yaml"), hand, 0o644))
	if err := m.Write(bare); err == nil {
		t.Fatal("overwrote a hand-written scenario")
	}
	if _, err := os.Stat(filepath.Join(bare, "maps")); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("made maps/ before refusing (stat: %v)", err)
	}
}

// Each file is on disk before it is renamed into place; the map is never
// missing; a copy of the old map is on disk before anything is replaced; and
// each step's directory is flushed before the next step, the last before
// that copy goes.
func TestWriteOrder(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	mapPath := filepath.Join(dir, "maps", "pair.yaml")
	oldMap, err := os.ReadFile(mapPath)
	must(t, err)
	copies := func() []string {
		c, _ := filepath.Glob(filepath.Join(dir, "maps", "*.old"))
		return c
	}

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	synced := map[string]bool{}
	var steps []string
	syncFile = func(f *os.File) error {
		synced[f.Name()] = true
		return f.Sync()
	}
	renameFile = func(from, to string) error {
		if !synced[from] {
			t.Errorf("%s is renamed before it is on disk", filepath.Base(from))
		}
		if _, err := os.Stat(mapPath); err != nil {
			t.Errorf("no map as %s is renamed: %v", filepath.Base(from), err)
		}
		if c := copies(); len(c) != 1 || !synced[c[0]] {
			t.Errorf("copies of the old map on disk as %s is renamed: %v", filepath.Base(from), c)
		} else if b, _ := os.ReadFile(c[0]); !bytes.Equal(b, oldMap) {
			t.Error("the copy is not the old map")
		}
		steps = append(steps, "rename "+filepath.Base(filepath.Dir(to)))
		return os.Rename(from, to)
	}
	syncDir = func(d string) error {
		steps = append(steps, "flush "+filepath.Base(d))
		if len(copies()) != 1 {
			t.Errorf("%s is flushed after the copy of the old map went", d)
		}
		return flushDir(d)
	}
	defer func() { syncFile, renameFile, syncDir = (*os.File).Sync, os.Rename, flushDir }()
	must(t, other.Write(dir))
	// The copy's entry, then each rename, on disk before the next step.
	want := []string{"flush maps", "rename maps", "flush maps", "rename scenarios", "flush scenarios"}
	if !slices.Equal(steps, want) {
		t.Errorf("steps %q, want %q", steps, want)
	}
	if c := copies(); len(c) != 0 {
		t.Errorf("the copy of the old map is left: %v", c)
	}
}

// Should the map's rename not reach the disk, the scenario's is not tried:
// the old pair goes back.
func TestFailedFlushKeepsTheOldPair(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	mapPath, scenPath := filepath.Join(dir, "maps", "pair.yaml"), filepath.Join(dir, "scenarios", "pair.yaml")
	mapBefore, err := os.ReadFile(mapPath)
	must(t, err)
	scenBefore, err := os.ReadFile(scenPath)
	must(t, err)

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	renamed := false
	renameFile = func(from, to string) error {
		renamed = renamed || to == mapPath
		return os.Rename(from, to)
	}
	syncDir = func(d string) error {
		if renamed {
			return errors.New("flush failed")
		}
		return flushDir(d)
	}
	defer func() { renameFile, syncDir = os.Rename, flushDir }()
	if err := other.Write(dir); err == nil {
		t.Fatal("Write succeeded")
	}
	mapAfter, err := os.ReadFile(mapPath)
	must(t, err)
	scenAfter, err := os.ReadFile(scenPath)
	must(t, err)
	if !bytes.Equal(mapAfter, mapBefore) || !bytes.Equal(scenAfter, scenBefore) {
		t.Fatal("the old pair is not as it was")
	}
	if c, _ := filepath.Glob(filepath.Join(dir, "maps", "*.old")); len(c) != 0 {
		t.Errorf("left %v", c)
	}
}

// What is there is looked at once, while checking. Should a later look fail,
// the old map must still not be lost when the scenario's rename fails too.
func TestOldMapSurvivesALaterStatFailure(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	mapPath, scenPath := filepath.Join(dir, "maps", "pair.yaml"), filepath.Join(dir, "scenarios", "pair.yaml")
	mapBefore, err := os.ReadFile(mapPath)
	must(t, err)
	scenBefore, err := os.ReadFile(scenPath)
	must(t, err)

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	checked := false // the scenario, checked second, has been looked at
	statFile = func(name string) (os.FileInfo, error) {
		if name == scenPath {
			checked = true
		} else if checked {
			return nil, errors.New("stat failed")
		}
		return os.Stat(name)
	}
	renameFile = func(from, to string) error {
		if to == scenPath {
			return errors.New("held open")
		}
		return os.Rename(from, to)
	}
	defer func() { statFile, renameFile = os.Stat, os.Rename }()
	if err := other.Write(dir); err == nil {
		t.Fatal("Write succeeded")
	}
	mapAfter, err := os.ReadFile(mapPath)
	must(t, err)
	scenAfter, err := os.ReadFile(scenPath)
	must(t, err)
	if !bytes.Equal(mapAfter, mapBefore) || !bytes.Equal(scenAfter, scenBefore) {
		t.Fatal("the old pair is not as it was")
	}
}

func TestSpacingLimits(t *testing.T) {
	top := MaxSpacing(withRules(t, Options{}).Rules)
	for _, sp := range []float64{math.NaN(), math.Inf(1), math.Inf(-1), 4, top + 1, maxSpacing + 1, 60000} {
		if _, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Spacing: sp})); err == nil {
			t.Errorf("spacing %v was accepted", sp)
		}
	}
	// The largest spacing allowed still makes a map the server loads, with
	// hubs a minority: the supply range spans several provinces.
	m, err := Generate(withRules(t, Options{Seed: 4, Land: 200, Spacing: top}))
	must(t, err)
	w := load(t, m)
	land, hubs := 0, 0
	for _, p := range w.Provinces {
		if w.Terrains[p.Terrain].Passable {
			land++
			if p.Hub {
				hubs++
			}
		}
	}
	if hubs > land/8 {
		t.Errorf("spacing %.0f km: %d hubs for %d land provinces", top, hubs, land)
	}
	t.Logf("largest spacing %.0f km: %d hubs for %d land provinces", top, hubs, land)
}

// Two land cells that share a border longer than a corner are adjacent, at
// any spacing: the threshold scales with the cells.
func TestBordersScaleWithSpacing(t *testing.T) {
	for _, sp := range []float64{5, 20, MaxSpacing(withRules(t, Options{}).Rules)} {
		m, err := Generate(withRules(t, Options{Seed: 3, Land: 200, Spacing: sp}))
		must(t, err)
		missing, short := 0, 0
		for e, o := range m.tri.Halfedges {
			if o < e {
				continue
			}
			a, b := m.tri.Triangles[e], m.tri.Triangles[nextHalfedge(e)]
			if !m.Provinces[a].Land || !m.Provinces[b].Land {
				continue
			}
			ax, ay := m.circumcenter(e / 3)
			bx, by := m.circumcenter(o / 3)
			length := math.Hypot(ax-bx, ay-by)
			if length >= sp*borderShare && m.edgeBetween(a, b) < 0 {
				missing++
			}
			if length >= sp*borderShare && length < 1 {
				short++ // borders a fixed 1 km threshold would have dropped
			}
		}
		if missing > 0 {
			t.Errorf("spacing %.0f km: %d land borders without an edge", sp, missing)
		}
		t.Logf("spacing %.0f km: %d edges, %d of them shorter than 1 km", sp, len(m.Edges), short)
	}
}

// A rename that fails after the map was replaced puts the old map back.
func TestFailedRenameKeepsTheOldPair(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	mapPath := filepath.Join(dir, "maps", "pair.yaml")
	before, err := os.ReadFile(mapPath)
	must(t, err)

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	scenPath := filepath.Join(dir, "scenarios", "pair.yaml")
	renameFile = func(from, to string) error {
		if to == scenPath {
			return errors.New("the scenario is held open")
		}
		return os.Rename(from, to)
	}
	defer func() { renameFile = os.Rename }()
	if err := other.Write(dir); err == nil {
		t.Fatal("Write succeeded")
	}
	after, err := os.ReadFile(mapPath)
	must(t, err)
	if string(after) != string(before) {
		t.Fatal("a new map is left next to the old scenario")
	}
	for _, sub := range []string{"maps", "scenarios"} {
		entries, err := os.ReadDir(filepath.Join(dir, sub))
		must(t, err)
		if len(entries) != 1 {
			t.Fatalf("left behind in %s/: %d files", sub, len(entries))
		}
	}
}

// If the old map cannot be put back either, it stays under its backup name,
// and the error says where. The new map goes, so that it is not loaded with
// the old scenario.
func TestFailedPutBackKeepsTheOldMap(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	mapPath := filepath.Join(dir, "maps", "pair.yaml")
	before, err := os.ReadFile(mapPath)
	must(t, err)
	scenBefore, err := os.ReadFile(filepath.Join(dir, "scenarios", "pair.yaml"))
	must(t, err)

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	scenPath := filepath.Join(dir, "scenarios", "pair.yaml")
	renameFile = func(from, to string) error {
		if to == scenPath || strings.HasSuffix(from, ".old") {
			return errors.New("held open")
		}
		return os.Rename(from, to)
	}
	defer func() { renameFile = os.Rename }()
	err = other.Write(dir)
	if err == nil {
		t.Fatal("Write succeeded")
	}
	backups, _ := filepath.Glob(filepath.Join(dir, "maps", "*.old"))
	if len(backups) != 1 {
		t.Fatalf("backups of the old map: %v (error: %v)", backups, err)
	}
	kept, err2 := os.ReadFile(backups[0])
	must(t, err2)
	if string(kept) != string(before) {
		t.Fatal("the backup is not the old map")
	}
	if !strings.Contains(err.Error(), backups[0]) {
		t.Fatalf("the error does not say where the old map is: %v", err)
	}
	if _, err := os.Stat(mapPath); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the new map is left next to the old scenario (stat: %v)", err)
	}
	scenAfter, err := os.ReadFile(scenPath)
	must(t, err)
	if string(scenAfter) != string(scenBefore) {
		t.Fatal("the scenario changed")
	}
}

// Without a spacing, the generator takes 40 km, or the most the rules allow if that is less.
func TestDefaultSpacingFollowsTheRules(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60}))
	must(t, err)
	if m.Opt.Spacing != defaultSpacing {
		t.Errorf("default spacing %v, want %v", m.Opt.Spacing, defaultSpacing)
	}
	o := withRules(t, Options{Seed: 1, Land: 60})
	o.Rules.SupplyMaxRange = 239 // allows 39.83 km
	top := MaxSpacing(o.Rules)
	if top >= defaultSpacing {
		t.Fatalf("the test needs rules that allow less than %v km, got %v", defaultSpacing, top)
	}
	m, err = Generate(o)
	must(t, err)
	if m.Opt.Spacing != top {
		t.Errorf("default spacing %v under a short supply range, want %v", m.Opt.Spacing, top)
	}
	o.Spacing = defaultSpacing
	_, err = Generate(o)
	if err == nil || !strings.Contains(err.Error(), "5 to 39.8 km") {
		t.Errorf("40 km under a short supply range: %v", err)
	}
}

// A supply range too short for any spacing is named as the cause, rather than an empty range of spacings.
func TestTooShortSupplyRange(t *testing.T) {
	for _, sp := range []float64{0, minSpacing} {
		o := withRules(t, Options{Seed: 1, Land: 60, Spacing: sp})
		o.Rules.SupplyMaxRange = 24 // allows 4 km
		_, err := Generate(o)
		if err == nil || !strings.Contains(err.Error(), "supply.max_range in rules.yaml (24 km) is too short") {
			t.Errorf("spacing %v: %v", sp, err)
		}
	}
}

// Too many land provinces are refused before anything is generated, at a
// limit that keeps the map within what the server loads: there are at most
// round(land/stateSize) states, and points at least the spacing apart number
// at most 1.16 per spacing², about three times the land over the area place() samples.
func TestLandLimitFitsTheLoader(t *testing.T) {
	if math.Round(float64(maxLand)/stateSize) > gamedata.MaxStates || 3*maxLand > gamedata.MaxProvinces {
		t.Fatalf("%d land provinces may not load", maxLand)
	}
	_, err := Generate(withRules(t, Options{Seed: 1, Land: maxLand + 1}))
	if err == nil || !strings.Contains(err.Error(), fmt.Sprintf("50 to %d land provinces", maxLand)) {
		t.Errorf("%d land provinces: %v", maxLand+1, err)
	}
}

// Adding sources one at a time gives exactly the distances of one run over all of them.
func TestAddSourceMatchesDijkstra(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 5, Land: 300}))
	must(t, err)
	own := func(i int) bool { return m.Provinces[i].Land && m.States[m.Provinces[i].State].Faction == 0 }
	cost := func(e, to int) float64 {
		return float64(m.Edges[e].Dist) * m.Opt.Rules.MoveCost[m.Provinces[to].Terrain]
	}
	var mine []int
	for i := range m.Provinces {
		if own(i) {
			mine = append(mine, i)
		}
	}
	sources := []int{mine[0]}
	dist, _ := m.dijkstra(sources, own, cost)
	for k := 1; k < 12; k++ {
		s := mine[k*len(mine)/12]
		sources = append(sources, s)
		m.addSource(dist, s, own, cost)
		want, _ := m.dijkstra(sources, own, cost)
		for _, i := range mine {
			if dist[i] != want[i] {
				t.Fatalf("after %d sources, province %d: %v, want %v", len(sources), i, dist[i], want[i])
			}
		}
	}
	m.addSource(dist, sources[3], own, cost) // a source again changes nothing
	want, _ := m.dijkstra(sources, own, cost)
	if !slices.Equal(dist, want) {
		t.Fatal("adding a source twice changed the distances")
	}
}

// Every name the generator accepts makes a pair the server loads, including
// names that YAML would read as something other than a string.
func TestAnyValidNameLoads(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60}))
	must(t, err)
	for _, name := range []string{"null", "true", "no", "0", "1e3", "0x1f"} {
		m.Opt.Name = name
		w := load(t, m) // fails the test if the server cannot load it
		if len(w.Provinces) != len(m.Provinces) {
			t.Errorf("%s: %d provinces loaded, want %d", name, len(w.Provinces), len(m.Provinces))
		}
	}
}

// The generator reads the rules as the server does: it refuses what the
// server refuses, and takes the same numbers from what the server accepts, so
// that it never makes a map for rules other than those the game runs on.
func TestRulesReadLikeTheServer(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "agree"}))
	must(t, err)
	base, err := os.ReadFile("../../../data/rules.yaml")
	must(t, err)
	units, err := os.ReadFile("../../../data/units.yaml")
	must(t, err)
	// both changes old to new in rules.yaml, or in units.yaml if old starts with "units:".
	both := func(old, new string) (*sim.World, Rules, error, error) {
		t.Helper()
		rules, unitsNow := base, units
		if o, ok := strings.CutPrefix(old, "units:"); ok {
			if !bytes.Contains(units, []byte(o)) {
				t.Fatalf("units.yaml has no %q", o)
			}
			unitsNow = bytes.Replace(units, []byte(o), []byte(new), 1)
		} else {
			if !bytes.Contains(base, []byte(old)) {
				t.Fatalf("rules.yaml has no %q", old)
			}
			rules = bytes.Replace(base, []byte(old), []byte(new), 1)
		}
		dir := t.TempDir()
		must(t, os.WriteFile(filepath.Join(dir, "rules.yaml"), rules, 0o644))
		must(t, os.WriteFile(filepath.Join(dir, "units.yaml"), unitsNow, 0o644))
		must(t, m.Write(dir))
		w, serr := gamedata.Load(dir, "agree")
		r, gerr := ReadRules(dir)
		return w, r, serr, gerr
	}
	// Refused by the server, so by the generator too.
	for _, c := range [][2]string{
		{"max_range: 240", "max_range: 80"}, // not beyond full_range
		{"max_range: 240", "max_range: 1000001"},
		{"full_range: 80", "full_range: -1"},
		{"move_cost: 1000,", "move_cost: 0,"},
		{"move_cost: 1000,", "move_cost: 100001,"},
		// Plains twice, the second dearer: the generator would place hubs for the cost of either.
		{"move_cost: 1000,", "move_cost: 1000, defense_bonus: 0, combat_width: 80}\n  - {id: plains, name: Plains, move_cost: 3000,"},
		{"max_range: 240", "max_range: 240\n  railway_bonus: 2"}, // a field the server does not know
		{"defense_bonus: 150, combat_width: 70}", "defense_bonus: 150, combat_width: 0}"},
		{"units:  max_org: 1000", "  max_org: 0"},
		{"units:  speed: 4", "  speed: 4\n  morale: 3"},
	} {
		_, _, serr, gerr := both(c[0], c[1])
		if serr == nil {
			t.Errorf("%s: the server accepts it; the case tests nothing", c[1])
		} else if gerr == nil {
			t.Errorf("%s: the server refuses it (%v), the generator accepts it", c[1], serr)
		}
	}
	// Accepted by the server, read as the same numbers. Decimals among them:
	// the YAML decoder truncates them into the server's whole numbers.
	for _, c := range [][2]string{
		{"", ""},
		{"max_range: 240", "max_range: 250.5"},
		{"move_cost: 1000,", "move_cost: 1000.5,"},
	} {
		w, r, serr, gerr := both(c[0], c[1])
		if serr != nil || gerr != nil {
			t.Errorf("%q: server %v, generator %v", c[1], serr, gerr)
			continue
		}
		if r.SupplyMaxRange != float64(w.Rules.SupplyMaxRange) {
			t.Errorf("%q: supply max_range %v for the generator, %d for the server", c[1], r.SupplyMaxRange, w.Rules.SupplyMaxRange)
		}
		for _, tr := range w.Terrains {
			if tr.Passable && r.MoveCost[tr.Key] != float64(tr.MoveCost)/1000 {
				t.Errorf("%q: %s move_cost %v for the generator, %d‰ for the server", c[1], tr.Key, r.MoveCost[tr.Key], tr.MoveCost)
			}
		}
	}
}

// Every cell of a lake carries the lake's name. Lakes are rare on generated
// maps (none on seeds 1 to 12 with the defaults), so the lakes are given here.
func TestLakesAreNamedWhole(t *testing.T) {
	m := &Map{rng: rand.New(rand.NewPCG(1, 2)), Provinces: make([]Province, 7), lakes: [][]int{{1, 2, 3}, {5}}}
	m.Provinces[0].Land = true
	m.names()
	big, small := m.Provinces[1].Name, m.Provinces[5].Name
	if big == "" || small == "" || big == small {
		t.Fatalf("lake names %q and %q", big, small)
	}
	if m.Provinces[2].Name != big || m.Provinces[3].Name != big {
		t.Fatalf("cells of one lake named %q, %q, %q", big, m.Provinces[2].Name, m.Provinces[3].Name)
	}
	if m.Provinces[4].Name != "" || m.Provinces[6].Name != "" {
		t.Fatal("sea cells got names")
	}
}

func TestWaterTerrainsMustBeImpassable(t *testing.T) {
	for _, tc := range []struct {
		name   string
		break_ func(r *Rules)
	}{
		{"no sea", func(r *Rules) { delete(r.Impassable, "sea") }},
		{"a passable lake", func(r *Rules) { delete(r.Impassable, "lake"); r.MoveCost["lake"] = 1 }},
	} {
		o := withRules(t, Options{Seed: 1, Land: 60})
		tc.break_(&o.Rules)
		if _, err := Generate(o); err == nil {
			t.Errorf("%s: accepted", tc.name)
		}
	}
}

// A write that fails half way leaves the old map and scenario as they were.
func TestFailedWriteKeepsTheOldPair(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60, Name: "pair"}))
	must(t, err)
	dir := t.TempDir()
	must(t, m.Write(dir))
	before, err := os.ReadFile(filepath.Join(dir, "maps", "pair.yaml"))
	must(t, err)

	other, err := Generate(withRules(t, Options{Seed: 2, Land: 60, Name: "pair"}))
	must(t, err)
	// Neither the scenario nor its directory can be written: replacing the
	// file in place fails, and so does creating a new one next to it.
	scen := filepath.Join(dir, "scenarios")
	must(t, os.Chmod(filepath.Join(scen, "pair.yaml"), 0o444))
	must(t, os.Chmod(scen, 0o555))
	defer os.Chmod(scen, 0o755)
	if err := other.Write(dir); err == nil {
		t.Skip("the directory is writable anyway (running as root?)")
	}
	after, err := os.ReadFile(filepath.Join(dir, "maps", "pair.yaml"))
	must(t, err)
	if string(after) != string(before) {
		t.Fatal("the map was replaced although the scenario could not be")
	}
	entries, err := os.ReadDir(filepath.Join(dir, "maps"))
	must(t, err)
	if len(entries) != 1 {
		t.Fatalf("left behind in maps/: %d files", len(entries))
	}
}

func TestQuoteWord(t *testing.T) {
	for _, c := range []struct {
		s          string
		powerShell bool
		want       string
	}{
		{"../data", false, "../data"},
		{"/tmp/a,b=c@d", false, "/tmp/a,b=c@d"},
		{"my data/it's", false, `'my data/it'\''s'`},
		{"$HOME`x`", false, "'$HOME`x`'"},
		{`..\data`, true, `..\data`},
		{`C:\games\data`, true, `C:\games\data`},
		{`C:\my data\it's`, true, `'C:\my data\it''s'`},
		{`C:\a’b‘c`, true, `'C:\a’’b‘‘c'`},
		{`C:\a,b`, true, `'C:\a,b'`},
		{"@x", true, "'@x'"},
		{"$env:x `y`", true, "'$env:x `y`'"},
		{"", false, "''"},
		{"-maps.v2", true, "'-maps.v2'"},
		{"-maps.v2", false, "-maps.v2"},
		{"=data", false, "'=data'"},
		{"=data", true, "'=data'"},
		{"a=b", false, "a=b"},
	} {
		if got := quoteWord(c.s, c.powerShell); got != c.want {
			t.Errorf("quoteWord(%q, %v) = %s, want %s", c.s, c.powerShell, got, c.want)
		}
	}
}

// Whole-number distances are the exact square root, rounded once: equal
// squares give equal distances, so ties fall the same way on every CPU.
func TestHypotIsExactForWholeNumbers(t *testing.T) {
	for a := -80; a <= 80; a++ {
		for b := -80; b <= 80; b++ {
			want := math.Sqrt(float64(a*a + b*b))
			if got := hypot(float64(a), float64(b)); got != want {
				t.Fatalf("hypot(%d, %d) = %v, want %v", a, b, got, want)
			}
		}
	}
}
