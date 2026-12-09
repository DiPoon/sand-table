package fieldtest

import (
	"bytes"
	"fmt"
	"reflect"
	"slices"
	"strings"
	"testing"
)

type color uint8

type Base struct{ Kind uint16 }

type item struct {
	Base
	Name string
	Tags []color
}

type box struct {
	Tick     uint64
	Delta    int8
	Open     bool
	Full     bool
	Items    []item
	Location struct{ X, Y int32 }
}

// encode is a fake encoder of every field of box but those that skip lists,
// by the name of the field.
func encode(b *box, skip ...string) []byte {
	var buf bytes.Buffer
	put := func(name string, v any) {
		if !slices.Contains(skip, name) {
			fmt.Fprintf(&buf, "%v;", v)
		}
	}
	put("Tick", b.Tick)
	put("Delta", b.Delta)
	put("Open", b.Open)
	put("Full", b.Full)
	put("len(Items)", len(b.Items))
	for _, it := range b.Items {
		if slices.Contains(skip, "Items") {
			break
		}
		put("Kind", it.Kind)
		put("Name", it.Name)
		put("Tags", it.Tags)
	}
	put("X", b.Location.X)
	put("Y", b.Location.Y)
	return buf.Bytes()
}

// boxLeaves are the paths of a filled box.
var boxLeaves = []string{
	"box.Tick", "box.Delta", "box.Open", "box.Full", "box.Items",
	"box.Items[0].Base.Kind", "box.Items[0].Name", "box.Items[0].Tags", "box.Items[0].Tags[0]", "box.Items[0].Tags[1]",
	"box.Items[1].Base.Kind", "box.Items[1].Name", "box.Items[1].Tags", "box.Items[1].Tags[0]", "box.Items[1].Tags[1]",
	"box.Location.X", "box.Location.Y",
}

func TestFillReachesEveryLeaf(t *testing.T) {
	var b box
	Fill(&b)
	var paths []string
	seen := map[string]string{}
	Leaves(&b, func(l Leaf) {
		paths = append(paths, l.Path)
		if l.Value.IsZero() {
			t.Errorf("%s is zero", l.Path)
		}
		if k := l.Value.Kind(); k != reflect.Slice && k != reflect.Bool {
			v := fmt.Sprint(l.Value)
			if other, ok := seen[v]; ok {
				t.Errorf("%s and %s are both %s", l.Path, other, v)
			}
			seen[v] = l.Path
		}
	})
	if !slices.Equal(paths, boxLeaves) {
		t.Errorf("leaves:\n got  %v\n want %v", paths, boxLeaves)
	}
}

// More fields than 100 do not overflow the narrowest integers.
func TestFillStaysSmall(t *testing.T) {
	var v struct{ A [][][][][][][][]uint8 } // 2⁸ integers
	Fill(&v)
	n := 0
	Leaves(&v, func(l Leaf) {
		if l.Value.Kind() == reflect.Slice {
			return
		}
		n++
		if u := l.Value.Uint(); u < 1 || u > 100 {
			t.Errorf("%s is %d", l.Path, u)
		}
	})
	if n != 256 {
		t.Errorf("%d integers, want 256", n)
	}
}

func TestPerturbChangesOneLeafAndBack(t *testing.T) {
	var a, b box
	Fill(&a)
	Fill(&b)
	Leaves(&b, func(l Leaf) {
		undo := Perturb(l)
		d := Diff(&a, &b)
		if len(d) != 1 || !strings.HasPrefix(d[0], l.Path+" is ") {
			t.Errorf("%s changed: %q", l.Path, d)
		}
		undo()
		if !reflect.DeepEqual(a, b) {
			t.Fatalf("%s did not change back: %q", l.Path, Diff(&a, &b))
		}
	})
	// An empty slice grows as well.
	var empty box
	undo := Perturb(Leaf{"box.Items", reflect.ValueOf(&empty).Elem().FieldByName("Items")})
	if len(empty.Items) != 1 {
		t.Errorf("an empty slice has %d elements after Perturb", len(empty.Items))
	}
	undo()
	if empty.Items != nil {
		t.Error("an empty slice did not change back")
	}
}

// An encoder that leaves a field out is told exactly that field.
func TestUnnoticedNamesTheMissingField(t *testing.T) {
	for _, c := range []struct {
		skip, want []string
	}{
		{nil, nil},
		{[]string{"Tick"}, []string{"box.Tick"}},
		{[]string{"Open"}, []string{"box.Open"}},
		{[]string{"Y"}, []string{"box.Location.Y"}},
		{[]string{"Kind"}, []string{"box.Items[0].Base.Kind", "box.Items[1].Base.Kind"}},
		{[]string{"Name"}, []string{"box.Items[0].Name", "box.Items[1].Name"}},
		{[]string{"Tags"}, []string{
			"box.Items[0].Tags", "box.Items[0].Tags[0]", "box.Items[0].Tags[1]",
			"box.Items[1].Tags", "box.Items[1].Tags[0]", "box.Items[1].Tags[1]"}},
		{[]string{"Items"}, boxLeaves[5:15]}, // the length is still there
		{[]string{"Items", "len(Items)"}, boxLeaves[4:15]},
	} {
		var b box
		Fill(&b)
		was := encode(&b, c.skip...)
		got := Unnoticed(&b, func() bool { return !bytes.Equal(was, encode(&b, c.skip...)) })
		if !slices.Equal(got, c.want) {
			t.Errorf("without %v:\n got  %v\n want %v", c.skip, got, c.want)
		}
	}
}

func TestRoundTripNamesTheLostField(t *testing.T) {
	var b box
	Fill(&b)
	for _, c := range []struct {
		name string
		harm func(b *box)
		want string // in the first line; "" for none
	}{
		{"nothing lost", func(*box) {}, ""},
		{"a field", func(b *box) { b.Location.X = 0 }, "box.Location.X is 0, want "},
		{"a field of one element", func(b *box) { b.Items[1].Name = "" }, `box.Items[1].Name is "", want "`},
		{"an element", func(b *box) { b.Items = b.Items[:1] }, "box.Items is 1 elements, want 2 elements"},
		{"a slice", func(b *box) { b.Items[0].Tags = nil }, "box.Items[0].Tags is a nil slice, want 2 elements"},
		{"swapped booleans", func(b *box) { b.Open, b.Full = b.Full, b.Open }, "after a change to box.Open: box.Open is true, want false"},
		{"a constant", func(b *box) { b.Full = true }, "after a change to box.Full: box.Full is true, want false"},
	} {
		lines := RoundTrip(&b, func() any {
			out := b
			out.Items = slices.Clone(b.Items)
			c.harm(&out)
			return &out
		})
		if c.want == "" && len(lines) > 0 || c.want != "" && (len(lines) == 0 || !strings.HasPrefix(lines[0], c.want)) {
			t.Errorf("%s: %q, want %q", c.name, lines, c.want)
		}
	}
}

// Nil and empty slices are not reflect.DeepEqual, and neither are two types.
func TestDiffIsAsStrictAsDeepEqual(t *testing.T) {
	if d := Diff(&item{}, &item{Tags: []color{}}); len(d) != 1 {
		t.Errorf("nil and empty slice: %q", d)
	}
	if d := Diff(&item{}, &box{}); len(d) != 1 {
		t.Errorf("two types: %q", d)
	}
	if d := Diff(&item{}, &item{}); len(d) != 0 {
		t.Errorf("equal values: %q", d)
	}
}

// What fieldtest cannot check makes it panic with the name of the field.
func TestUnknownKindsPanic(t *testing.T) {
	type inner struct{ hidden int }
	for _, c := range []struct {
		v    any
		path string
	}{
		{&struct{ hidden int }{}, ".hidden"},
		{&struct{ In []inner }{}, ".In[0].hidden"},
		{&struct{ Bad map[string]int }{}, ".Bad"},
		{&struct{ Bad []map[string]int }{}, ".Bad[0]"},
		{&struct{ Bad *int }{}, ".Bad"},
		{&struct{ Bad any }{}, ".Bad"},
		{&struct{ Bad error }{}, ".Bad"},
		{&struct{ Bad [2]int }{}, ".Bad"},
		{&struct{ Bad float32 }{}, ".Bad"},
		{&struct{ Bad float64 }{}, ".Bad"},
		{&struct{ Bad complex128 }{}, ".Bad"},
		{&struct{ Bad func() }{}, ".Bad"},
		{&struct{ Bad chan int }{}, ".Bad"},
		{&struct{ Bad uintptr }{}, ".Bad"},
		{struct{ A int }{}, "not a pointer"},
		{new(int), "not a pointer"},
		{nil, "not a pointer"},
	} {
		func() {
			defer func() {
				if r := recover(); r == nil || !strings.Contains(fmt.Sprint(r), c.path) {
					t.Errorf("%T: %v, want a panic about %s", c.v, r, c.path)
				}
			}()
			Fill(c.v)
		}()
	}
}
