package transport

import (
	"strings"
	"testing"

	pb "sandtable/server/internal/pb/sandtable/v1"

	"sandtable/server/internal/fieldtest"
	"sandtable/server/internal/match"
	"sandtable/server/internal/sim"
	"sandtable/server/internal/sim/simtest"
	"sandtable/server/internal/view"

	"google.golang.org/protobuf/proto"
)

// The conversions in convert.go list the fields of what they convert by hand.
// These tests fail, with the path of the field, if a field is not on the list.

func TestWireCoversEveryFieldOfAView(t *testing.T) {
	var v view.View
	fieldtest.Fill(&v)
	for _, line := range fieldtest.RoundTrip(&v, func() any {
		return ViewFromPB(toPB(&v, nil).GetSnapshot())
	}) {
		t.Errorf("after a view goes over the wire, %s", line)
	}
}

func TestWireCoversEveryFieldOfADelta(t *testing.T) {
	var d view.Delta
	fieldtest.Fill(&d)
	for _, line := range fieldtest.RoundTrip(&d, func() any {
		return DeltaFromPB(toPB(&d, nil).GetDelta())
	}) {
		t.Errorf("after a delta goes over the wire, %s", line)
	}
}

// The other messages of a match, which the server only sends.
func TestWireCoversEveryFieldOfTheOtherMessages(t *testing.T) {
	wholeMessage[match.Welcome](t)
	wholeMessage[match.Status](t)
	wholeMessage[match.CommandResult](t)
	wholeMessage[match.Error](t)
}

func wholeMessage[T any](t *testing.T) {
	t.Helper()
	w := simtest.Grid(2, 2, 2, 1) // for the static data of a Welcome
	var m T
	fieldtest.Fill(&m)
	was := toPB(m, w)
	for _, path := range fieldtest.Unnoticed(&m, func() bool { return !proto.Equal(was, toPB(m, w)) }) {
		t.Errorf("toPB leaves out %s", path)
	}
}

// notSent is what staticToPB keeps from the client on purpose: the paths of
// the fields, each with all that is in it, and why.
var notSent = []struct{ path, why string }{
	{"World.Scenario", "the client has no use for it"},
	{"World.Rules", "the server alone simulates"},
	{"World.Regions[0]", `the "none" entry: on the wire, state ID = index + 1`},
	{"World.Regions[1].Provinces", "every province has its state with it"},
	{"World.Factions[0]", `the "none" entry: on the wire, faction ID = index + 1`},
	{"World.InitControl", "the first snapshot has it"},
	{"World.InitDivisions", "the first snapshot has them"},
}

// within reports whether path is that of a field, or of something in it: not
// of another one whose name merely begins the same.
func within(path, field string) bool {
	rest, ok := strings.CutPrefix(path, field)
	return ok && (rest == "" || rest[0] == '.' || rest[0] == '[')
}

func TestWithin(t *testing.T) {
	for path, want := range map[string]bool{
		"World.Rules": true, "World.Rules.RollMin": true, "World.Rules[1].X": true,
		"World.RulesOfWar": false, "World.Rule": false, "World": false,
	} {
		if within(path, "World.Rules") != want {
			t.Errorf("within(%q) = %v", path, !want)
		}
	}
}

func TestWireCoversEveryFieldOfTheStaticData(t *testing.T) {
	var w sim.World
	fieldtest.Fill(&w)
	// An edge is sent only from its end with the smaller ID: make every one
	// lead to a larger ID, also if that goes up by 1.
	for i := range w.Provinces {
		for j := range w.Provinces[i].Adj {
			w.Provinces[i].Adj[j].To = sim.ProvinceID(len(w.Provinces) + j)
		}
	}
	static := func() *pb.StaticData {
		s := staticToPB(&w)
		s.DataHash = nil // it changes with every field, sent or not
		return s
	}
	was := static()
	used := make([]bool, len(notSent))
	fieldtest.Leaves(&w, func(l fieldtest.Leaf) {
		undo := fieldtest.Perturb(l)
		sent := !proto.Equal(was, static())
		undo()
		listed := false
		for i, n := range notSent {
			if within(l.Path, n.path) {
				listed, used[i] = true, true
			}
		}
		if !sent && !listed {
			t.Errorf("staticToPB leaves out %s", l.Path)
		}
		if sent && listed {
			t.Errorf("staticToPB sends %s: take it off the notSent list, so that it is not left out again unseen", l.Path)
		}
	})
	for i, n := range notSent {
		if !used[i] {
			t.Errorf("notSent lists %s (%s), which is not there", n.path, n.why)
		}
	}
}
