package sim_test

import (
	"bytes"
	"testing"

	"sandtable/server/internal/fieldtest"
	"sandtable/server/internal/sim"
)

// The encoders in codec.go list the fields of what they encode by hand. These
// tests fail, with the path of the field, if a field is not on the list.

// A field missing from AppendState is in neither the state hash nor the
// snapshots: a recovered match has it at zero, and the hash is right.
func TestStateEncodingCoversEveryField(t *testing.T) {
	var s sim.State
	fieldtest.Fill(&s)
	was := sim.AppendState(nil, &s)
	for _, path := range fieldtest.Unnoticed(&s, func() bool { return !bytes.Equal(was, sim.AppendState(nil, &s)) }) {
		t.Errorf("AppendState leaves out %s", path)
	}
	for _, line := range fieldtest.RoundTrip(&s, func() any {
		got, err := sim.DecodeState(sim.AppendState(nil, &s))
		if err != nil {
			t.Fatalf("DecodeState does not read the fields that AppendState writes: %v", err)
		}
		return got
	}) {
		t.Errorf("after AppendState and DecodeState, %s", line)
	}
}

// A field missing from HashWorld can change without changing the data hash:
// recovery then accepts a log written with other data.
func TestDataHashCoversEveryField(t *testing.T) {
	var w sim.World
	fieldtest.Fill(&w)
	was := sim.HashWorld(&w)
	for _, path := range fieldtest.Unnoticed(&w, func() bool { return sim.HashWorld(&w) != was }) {
		t.Errorf("HashWorld leaves out %s", path)
	}
}

// A field missing from AppendCommand is not in the command log: a replay
// goes another way than the match did.
func TestCommandEncodingCoversEveryField(t *testing.T) {
	var c sim.Command
	fieldtest.Fill(&c)
	for _, line := range fieldtest.RoundTrip(&c, func() any {
		var e sim.Enc
		sim.AppendCommand(&e, c)
		d := sim.Dec{B: e.B}
		got := sim.ReadCommand(&d)
		if d.Err != nil || len(d.B) != 0 {
			t.Fatalf("ReadCommand does not read the fields that AppendCommand writes: error %v, %d bytes left", d.Err, len(d.B))
		}
		return &got
	}) {
		t.Errorf("after AppendCommand and ReadCommand, %s", line)
	}
}
