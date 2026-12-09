package gamedata_test

import (
	"maps"
	"reflect"
	"regexp"
	"slices"
	"strings"
	"testing"

	"sandtable/server/internal/fieldtest"
	"sandtable/server/internal/gamedata"
)

// The loader lists the fields it takes from the files by hand. One that it
// left out would be zero in every world it loads, whatever the files say.
func TestLoadCoversEveryField(t *testing.T) {
	index := regexp.MustCompile(`\[\d+\]`)
	set := map[string]bool{} // by path, all elements of a slice in one: whether any of them has a value
	for _, scenario := range []string{"sample", "generated"} {
		w, err := gamedata.Load("../../../data", scenario)
		if err != nil {
			t.Fatal(err)
		}
		fieldtest.Leaves(w, func(l fieldtest.Leaf) {
			if strings.HasPrefix(l.Path, "World.Regions[0].") {
				return // the "none" entry, which is not from the files
			}
			has := !l.Value.IsZero()
			if l.Value.Kind() == reflect.Slice {
				has = l.Value.Len() > 0
			}
			path := index.ReplaceAllString(l.Path, "[]")
			set[path] = set[path] || has
		})
	}
	for _, path := range slices.Sorted(maps.Keys(set)) {
		if !set[path] {
			t.Errorf("Load leaves out %s, or neither the sample nor the generated scenario has any", path)
		}
	}
}
