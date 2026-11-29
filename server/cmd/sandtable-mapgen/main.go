// Command sandtable-mapgen generates a fictional map and scenario into the
// data directory. See docs/land-war-plan.md section 4.
package main

import (
	"flag"
	"fmt"
	"math"
	"os"

	"sandtable/server/internal/mapgen"
)

func main() {
	var o mapgen.Options
	flag.Uint64Var(&o.Seed, "seed", 1, "seed: the same seed gives the same map")
	flag.StringVar(&o.Name, "name", "generated", "file name of the map and the scenario")
	flag.IntVar(&o.Land, "land", 800, "number of land provinces, about")
	flag.IntVar(&o.Factions, "factions", 2, "number of factions")
	flag.Float64Var(&o.Spacing, "spacing", 0, "km between neighbouring province centres (default 40, or less if the supply range in rules.yaml needs it)")
	dir := flag.String("data", "../data", "data directory")
	flag.Parse()
	set := map[string]bool{}
	flag.Visit(func(f *flag.Flag) { set[f.Name] = true })
	badSpacing := set["spacing"] && (!(o.Spacing > 0) || math.IsInf(o.Spacing, 0))
	if o.Land <= 0 || o.Factions <= 0 || badSpacing || o.Name == "" {
		// Options treats zero values as "use the default"; typed on the command line they are mistakes.
		fmt.Fprintln(os.Stderr, "error: -land, -factions and -spacing must be positive, and -name must not be empty")
		os.Exit(2)
	}
	var err error

	var m *mapgen.Map
	o.Rules, err = mapgen.ReadRules(*dir)
	if err == nil {
		m, err = mapgen.Generate(o)
	}
	if err == nil {
		err = m.Write(*dir)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(1)
	}
	land, rivers, rails, hubs := 0, 0, 0, 0
	for _, p := range m.Provinces {
		if p.Land {
			land++
		}
		if p.Hub {
			hubs++
		}
	}
	for _, e := range m.Edges {
		if e.River > 0 {
			rivers++
		}
		if e.Rail > 0 {
			rails++
		}
	}
	fmt.Printf("%s: %d provinces (%d land), %d edges, %d states, %d factions, %d river borders, %d railway edges, %d hubs, %d divisions; %.0f×%.0f km\n",
		m.Opt.Name, len(m.Provinces), land, len(m.Edges), len(m.States), len(m.Factions), rivers, rails, hubs, len(m.Divisions), m.W, m.H)
}
