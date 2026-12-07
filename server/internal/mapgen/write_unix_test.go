//go:build unix

package mapgen

import (
	"os"
	"path/filepath"
	"syscall"
	"testing"
)

// A new file follows the umask, as os.WriteFile would make it; a replaced one
// keeps its permissions.
func TestWrittenFilePermissions(t *testing.T) {
	m, err := Generate(withRules(t, Options{Seed: 1, Land: 60}))
	must(t, err)
	dir := t.TempDir()
	paths := []string{filepath.Join(dir, "maps", m.Opt.Name+".yaml"), filepath.Join(dir, "scenarios", m.Opt.Name+".yaml")}
	check := func(when string, want os.FileMode) {
		t.Helper()
		for _, p := range paths {
			st, err := os.Stat(p)
			must(t, err)
			if got := st.Mode().Perm(); got != want {
				t.Errorf("%s: %s is %04o, want %04o", when, filepath.Base(filepath.Dir(p)), got, want)
			}
		}
	}
	old := syscall.Umask(0o077)
	err = m.Write(dir)
	syscall.Umask(old)
	must(t, err)
	check("new under umask 077", 0o600)

	for _, p := range paths {
		must(t, os.Chmod(p, 0o664))
	}
	must(t, m.Write(dir))
	check("replaced", 0o664)
}
