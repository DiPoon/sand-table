package mapgen

import (
	"math/rand/v2"
	"regexp"
	"strings"
	"testing"
)

// spellable reports whether the namer's syllables can make w (lower case).
func spellable(w string) bool {
	alt := func(list []string) string { return "(?:" + strings.Join(list, "|") + ")" }
	word := regexp.MustCompile("^(?:" + alt(onsets) + alt(vowels) + alt(codas) + "){2,3}$")
	if len(w) > 12 {
		return false
	}
	if len(w) >= 4 && word.MatchString(w) {
		return true
	}
	for _, e := range endings {
		if e != "" && strings.HasSuffix(w, e) && len(w)-len(e) >= 4 && len(w)-len(e) < 7 && word.MatchString(w[:len(w)-len(e)]) {
			return true
		}
	}
	return false
}

func TestNoRealPlaceNames(t *testing.T) {
	n := newNamer(rand.New(rand.NewPCG(1, 2)))
	can := 0
	for w := range realNames {
		if w != strings.ToLower(w) || strings.ContainsFunc(w, func(r rune) bool { return r < 'a' || r > 'z' }) {
			t.Errorf("%q: the list holds lower-case letters only", w)
		}
		if n.free(strings.ToUpper(w[:1]) + w[1:]) {
			t.Errorf("%q would be given as a name", w)
		}
		if spellable(w) {
			can++
		}
	}
	// The syllables can spell these, so the list is what keeps them out.
	for _, w := range []string{"boston", "milan", "dover", "berlin", "paris", "london"} {
		if !spellable(w) || !realNames[w] {
			t.Errorf("%q: spellable %v, listed %v", w, spellable(w), realNames[w])
		}
	}
	if spellable("tokyo") || !spellable("veldora") {
		t.Error("spellable is wrong")
	}
	if !n.free("Veldora") {
		t.Error("a made-up name is refused")
	}
	t.Logf("%d real names, %d of them spellable", len(realNames), can)
}
