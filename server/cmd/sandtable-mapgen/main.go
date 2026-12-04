// Command sandtable-mapgen generates a fictional map and scenario into the
// data directory. See docs/land-war-plan.md section 4.
package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"math"
	"os"
	"strings"

	"sandtable/server/internal/mapgen"
)

// parseArgs reads the command line: the options and the data directory.
// It reports any error, and the usage, to out itself.
func parseArgs(args []string, out io.Writer) (o mapgen.Options, dir string, err error) {
	fs := flag.NewFlagSet("sandtable-mapgen", flag.ContinueOnError)
	fs.SetOutput(out)
	fs.Uint64Var(&o.Seed, "seed", 1, "seed: the same seed gives the same map")
	fs.StringVar(&o.Name, "name", "generated", "file name of the map and the scenario")
	fs.IntVar(&o.Land, "land", 800, "number of land provinces, about")
	fs.IntVar(&o.Factions, "factions", 2, "number of factions")
	fs.Float64Var(&o.Spacing, "spacing", 0, "km between neighbouring province centres (default 40, or less if the supply range in rules.yaml needs it)")
	fs.StringVar(&dir, "data", mapgen.DefaultData, "data directory")
	if err := fs.Parse(args); err != nil {
		return o, dir, err // the flag package has reported it
	}
	fail := func(err error) (mapgen.Options, string, error) {
		fmt.Fprintln(out, "error:", err)
		return o, dir, err
	}
	if fs.NArg() > 0 {
		return fail(fmt.Errorf("unexpected arguments: %q", fs.Args()))
	}
	set := map[string]bool{}
	fs.Visit(func(f *flag.Flag) { set[f.Name] = true })
	badSpacing := set["spacing"] && (!(o.Spacing > 0) || math.IsInf(o.Spacing, 0))
	if o.Land <= 0 || o.Factions <= 0 || badSpacing || o.Name == "" {
		// Options treats zero values as "use the default"; typed on the command line they are mistakes.
		return fail(errors.New("-land, -factions and -spacing must be positive, and -name must not be empty"))
	}
	return o, dir, nil
}

func main() {
	o, dir, err := parseArgs(os.Args[1:], os.Stderr)
	if errors.Is(err, flag.ErrHelp) {
		os.Exit(0)
	}
	if err != nil {
		os.Exit(2)
	}

	var m *mapgen.Map
	o.Rules, err = mapgen.ReadRules(dir)
	if err == nil {
		m, err = mapgen.Generate(o)
	}
	if err == nil {
		err = m.Write(dir)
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
	if w := unevenWarning(m); w != "" {
		fmt.Fprintln(os.Stderr, w)
	}
}

// unevenWarning tells, if the factions' land could not be evened out, how
// uneven it is and what to change. The map is still written and playable.
func unevenWarning(m *mapgen.Map) string {
	if m.Balanced() {
		return ""
	}
	var shares []string
	for _, s := range m.Shares() {
		shares = append(shares, fmt.Sprintf("%.2f", s))
	}
	return "warning: the factions' land is uneven, " + strings.Join(shares, ", ") + " times a fair share each: " +
		"its states are too coarse for that many factions. Give it about 50 land provinces a faction (-land), or fewer -factions."
}
