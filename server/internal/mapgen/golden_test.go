package mapgen

import (
	"crypto/sha256"
	"fmt"
	"testing"
)

// golden holds the SHA-256 of the two files that some options make, the map
// and the scenario. They must be the same on every CPU architecture. Where a
// multiplication and an addition are fused, as Go does on arm64, the sum is
// rounded once instead of twice: a height or a distance comes out a little
// different, and a tie may fall the other way. The first options are ones for
// which it did.
//
// When the generator or the data it reads (rules.yaml, units.yaml) changes on
// purpose, paste what the test prints.
var golden = []struct {
	o                   Options
	mapSum, scenarioSum string
}{
	{Options{Seed: 11, Land: 800, Factions: 3, Spacing: 13.7},
		"ee21353e6314de4da788d2f0e163751340f770ceec443cbd4c03ff3ef296add6",
		"215264ff614a08c29045c3f78baaf8691e6499e99b2e9f55e54b87bd593be220"},
	{Options{Seed: 1, Land: 200, Factions: 2, Spacing: 40},
		"79a45ecf23bf3bb3a9a24bf1dce17fee4a228998063efac2fefff57bc887b0b2",
		"986479f33e216810ed19a8ed1a0362fdc66f38d175efe114a1a40d1c422cadf3"},
	{Options{Seed: 2, Land: 200, Factions: 3, Spacing: 7.9},
		"9919edb1591abcd2ecbf0c915d2046e754b7dbee6893ed3b9e302010d4c5df20",
		"2ff5d1fc8251163cd4d0b03cb01da5f5d6003c5bb0e6dd9df3463259ad29a47b"},
	{Options{Seed: 3, Land: 800, Factions: 2, Spacing: 33.3},
		"6413dec3670cd71016335b29813b7ea4bd9d2bdabc37444fff4d9d4ac6509fcf",
		"53ea36f697a021d5865cbb51c779efc82c17ec4a22f143753fba883aea1b309a"},
	{Options{Seed: 4, Land: 800, Factions: 8, Spacing: 40},
		"9c9a1af0dd6f6aec8283ab10eeaab8795dba79c19a99b90a09b71cc50072dea4",
		"8eda788847cc000dc06ad45d6a8a93cd77e90b25c49854ccb5c5ef90e72e6d63"},
	{Options{Seed: 5, Land: 2000, Factions: 2, Spacing: 19.1},
		"be8956ae711c0fa6596e423437c8201bdb8dc1ab9504dbe6517b56670bee7b35",
		"a351c47bbbb5036868f89c90cc87e8ef4d78c1bee01210698e02f7157acc1637"},
	{Options{Seed: 6, Land: 2000, Factions: 8, Spacing: 27.3},
		"201bbd74fc68b6361a6de552d05d953268e996f25de46abd8f338d9afc7e31b1",
		"778cfab214bd9115483e85eb7b9fb64aa265401f0d72ef964cd8e30a747e0eed"},
}

func TestGoldenFiles(t *testing.T) {
	for _, g := range golden {
		m, err := Generate(withRules(t, g.o))
		must(t, err)
		// The files say where they go, but not if it is the default directory.
		mapSum := fmt.Sprintf("%x", sha256.Sum256(m.MapYAML(DefaultData)))
		scenarioSum := fmt.Sprintf("%x", sha256.Sum256(m.ScenarioYAML(DefaultData)))
		if mapSum != g.mapSum || scenarioSum != g.scenarioSum {
			t.Errorf("other files than before (map changed: %v, scenario changed: %v):\n\t{Options{Seed: %d, Land: %d, Factions: %d, Spacing: %v},\n\t\t%q,\n\t\t%q},",
				mapSum != g.mapSum, scenarioSum != g.scenarioSum, g.o.Seed, g.o.Land, g.o.Factions, g.o.Spacing, mapSum, scenarioSum)
		}
	}
}
