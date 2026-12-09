// Package fieldtest helps tests find the fields that a hand-written list of
// fields (an encoder, a comparison, a conversion) leaves out. It walks values
// by reflection, so a field added to a struct is checked without changing the
// tests. Only tests import it.
//
// It knows structs of exported fields, slices, booleans, integers and
// strings, which is all that the checked types are made of. At anything else
// it panics with the path of the field, rather than leave it unchecked.
//
// What the values mean is not its business: a filled state is not a state a
// match could be in.
package fieldtest

import (
	"fmt"
	"reflect"
)

// Leaf is a place in a value that changes on its own: a boolean, an integer
// or a string, or a slice, which stands for its length. The elements of a
// slice have leaves of their own.
type Leaf struct {
	Path  string // such as World.Regions[1].Infrastructure
	Value reflect.Value
}

// Leaves calls f for every leaf of *v, v being a pointer to a struct, in the
// order of the fields. f may change the leaf: elements it adds to a slice are
// visited after it.
func Leaves(v any, f func(Leaf)) {
	p := reflect.ValueOf(v)
	if p.Kind() != reflect.Pointer || p.Elem().Kind() != reflect.Struct {
		panic(fmt.Sprintf("fieldtest: %T is not a pointer to a struct", v))
	}
	walk(p.Type().Elem().Name(), p.Elem(), f)
}

func walk(path string, v reflect.Value, f func(Leaf)) {
	switch v.Kind() {
	case reflect.Bool, reflect.String,
		reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64,
		reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		f(Leaf{path, v})
	case reflect.Slice:
		f(Leaf{path, v})
		for i := range v.Len() {
			walk(fmt.Sprintf("%s[%d]", path, i), v.Index(i), f)
		}
	case reflect.Struct:
		for i := range v.NumField() {
			field := v.Type().Field(i)
			name := path + "." + field.Name
			if !field.IsExported() {
				panic(fmt.Sprintf("fieldtest: %s is not exported, and cannot be checked", name))
			}
			walk(name, v.Field(i), f)
		}
	default:
		panic(fmt.Sprintf("fieldtest: %s is a %s, which fieldtest does not know how to check", path, v.Type()))
	}
}

// Fill sets every field of *v that can be reached to a value that is not
// zero: slices get two elements, booleans true, strings are all different,
// and integers count from 1 to 100, which even a uint8 holds, over and over.
func Fill(v any) {
	n := 0
	Leaves(v, func(l Leaf) {
		switch {
		case l.Value.Kind() == reflect.Slice:
			l.Value.Set(reflect.MakeSlice(l.Value.Type(), 2, 2))
		case l.Value.Kind() == reflect.Bool:
			l.Value.SetBool(true)
		case l.Value.Kind() == reflect.String:
			n++
			l.Value.SetString(fmt.Sprintf("s%d", n))
		case l.Value.CanInt():
			l.Value.SetInt(int64(n%100 + 1))
			n++
		default:
			l.Value.SetUint(uint64(n%100 + 1))
			n++
		}
	})
}

// Perturb changes a leaf and returns the function that changes it back. An
// integer goes up by one, a boolean flips, a string gets a character more,
// and a slice a copy of its last element.
func Perturb(l Leaf) (undo func()) {
	old := reflect.New(l.Value.Type()).Elem()
	old.Set(l.Value)
	switch {
	case l.Value.Kind() == reflect.Slice:
		n := l.Value.Len()
		longer := reflect.MakeSlice(l.Value.Type(), n+1, n+1) // never in the old one's spare capacity
		reflect.Copy(longer, l.Value)
		if n > 0 {
			longer.Index(n).Set(l.Value.Index(n - 1))
		}
		l.Value.Set(longer)
	case l.Value.Kind() == reflect.Bool:
		l.Value.SetBool(!l.Value.Bool())
	case l.Value.Kind() == reflect.String:
		l.Value.SetString(l.Value.String() + "+")
	case l.Value.CanInt():
		l.Value.SetInt(l.Value.Int() + 1)
	default:
		l.Value.SetUint(l.Value.Uint() + 1)
	}
	return func() { l.Value.Set(old) }
}

// Unnoticed changes the leaves of *v one at a time, each back before the
// next, and returns the paths of those whose change noticed does not see.
func Unnoticed(v any, noticed func() bool) []string {
	var paths []string
	Leaves(v, func(l Leaf) {
		undo := Perturb(l)
		if !noticed() {
			paths = append(paths, l.Path)
		}
		undo()
	})
	return paths
}

// Diff returns a line for every leaf that differs between *want and *got,
// pointers to structs of the same type. It returns none if, and only if, they
// are reflect.DeepEqual.
func Diff(want, got any) []string {
	show := func(l Leaf) string {
		switch {
		case l.Value.Kind() == reflect.String:
			return fmt.Sprintf("%q", l.Value)
		case l.Value.Kind() != reflect.Slice:
			return fmt.Sprint(l.Value)
		case l.Value.IsNil():
			return "a nil slice"
		}
		return fmt.Sprintf("%d elements", l.Value.Len())
	}
	theirs := map[string]string{}
	Leaves(got, func(l Leaf) { theirs[l.Path] = show(l) })
	var lines []string
	Leaves(want, func(l Leaf) {
		// One that is missing is in a slice that is shorter there, and already in lines.
		if g, ok := theirs[l.Path]; ok && g != show(l) {
			lines = append(lines, fmt.Sprintf("%s is %s, want %s", l.Path, g, show(l)))
		}
	})
	if len(lines) == 0 && !reflect.DeepEqual(want, got) {
		lines = append(lines, fmt.Sprintf("%T and %T are not equal, though no field differs", want, got))
	}
	return lines
}

// RoundTrip returns a line for everything that *v loses in trip, which is to
// convert *v to another form and back, and to return a pointer to the result.
// If nothing is lost it changes the leaves of *v one at a time, to tell apart
// fields of the same value, such as booleans that come back as each other.
func RoundTrip(v any, trip func() any) []string {
	lines := Diff(v, trip())
	if len(lines) > 0 {
		return lines
	}
	Leaves(v, func(l Leaf) {
		undo := Perturb(l)
		for _, d := range Diff(v, trip()) {
			lines = append(lines, fmt.Sprintf("after a change to %s: %s", l.Path, d))
		}
		undo()
	})
	return lines
}
