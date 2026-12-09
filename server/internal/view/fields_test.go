package view_test

import (
	"testing"

	"sandtable/server/internal/fieldtest"
	"sandtable/server/internal/sim"
	"sandtable/server/internal/view"
)

// filled returns a view with every field set, the same one each time.
func filled() *view.View {
	var v view.View
	fieldtest.Fill(&v)
	for i := range v.Divisions {
		v.Divisions[i].ID = sim.DivisionID(10 * (i + 1)) // ascending, also if one goes up by 1
	}
	return &v
}

// Build sets every field of a view. One that it left out would be zero on the
// server, and would reach the client as zero however well it is sent.
func TestBuildCoversEveryField(t *testing.T) {
	var s sim.State
	fieldtest.Fill(&s)
	// Faction 1 has and sees everything. Its divisions are in province 1, as
	// province 0 would look like a field left out.
	w := &sim.World{Provinces: make([]sim.Province, len(s.Provinces))}
	for i := range s.Provinces {
		s.Provinces[i].Controller = 1
	}
	for i := range s.Divisions {
		s.Divisions[i].Faction, s.Divisions[i].Loc = 1, 1
	}
	v := view.Build(w, &s, 1)
	if len(v.Provinces) != len(s.Provinces) || len(v.Divisions) != len(s.Divisions) {
		t.Fatalf("view.Build shows %d provinces and %d divisions of %d and %d",
			len(v.Provinces), len(v.Divisions), len(s.Provinces), len(s.Divisions))
	}
	fieldtest.Leaves(v, func(l fieldtest.Leaf) {
		if l.Value.IsZero() {
			t.Errorf("view.Build leaves out %s", l.Path)
		}
	})
}

// Whatever changes in a view, Equal sees it and the delta takes it to the
// client. A field that the comparison of divisions left out would change on
// the server alone; TestSnapshotPlusDeltasEqualsView, which relies on the same
// comparison, would not see it either.
func TestDeltaCoversEveryField(t *testing.T) {
	prev, cur := filled(), filled()
	if !view.Equal(prev, cur) {
		t.Fatal("view.Equal: a view is not equal to its copy")
	}
	fieldtest.Leaves(cur, func(l fieldtest.Leaf) {
		if l.Path == "View.Provinces" {
			return // a match keeps its number of provinces
		}
		undo := fieldtest.Perturb(l)
		defer undo()
		if l.Path == "View.Divisions" {
			cur.Divisions[len(cur.Divisions)-1].ID = 100 // the new one comes last
		}
		if view.Equal(prev, cur) {
			t.Errorf("view.Equal does not see a change of %s", l.Path)
		}
		client := filled()
		view.Apply(client, view.Diff(prev, cur, nil))
		for _, line := range fieldtest.Diff(cur, client) {
			t.Errorf("view.Diff and view.Apply do not take a change of %s to the client: %s", l.Path, line)
		}
	})
}
