package transport

import (
	"strings"
	"testing"

	pb "sandtable/server/internal/pb/sandtable/v1"

	"sandtable/server/internal/fieldtest"
	"sandtable/server/internal/sim"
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

// notSent is what staticToPB keeps from the client on purpose: how the paths
// of the fields begin, and why.
var notSent = []struct{ prefix, why string }{
	{"World.Scenario", "the client has no use for it"},
	{"World.Rules.", "the server alone simulates"},
	{"World.Regions[0].", `the "none" entry: on the wire, state ID = index + 1`},
	{"World.Regions[1].Provinces", "every province has its state with it"},
	{"World.Factions[0].", `the "none" entry: on the wire, faction ID = index + 1`},
	{"World.InitControl", "the first snapshot has it"},
	{"World.InitDivisions", "the first snapshot has them"},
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
			if strings.HasPrefix(l.Path, n.prefix) {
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
			t.Errorf("notSent lists %s (%s), which is not there", n.prefix, n.why)
		}
	}
}
