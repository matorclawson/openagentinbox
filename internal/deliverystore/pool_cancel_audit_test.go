package deliverystore

import (
	"context"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

// This checks pool acquisition only. It does not establish SQLite lock-wait,
// statement interruption, rollback, or commit behavior.
func TestWriterPoolWaitCancellationAudit(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "pool.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	conn, err := s.Writer().Conn(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	start := time.Now()
	_, err = s.Writer().ExecContext(ctx, "SELECT 1")
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("pool wait: got %v", err)
	}
	if elapsed := time.Since(start); elapsed > 3*time.Second {
		t.Fatalf("pool wait took %s", elapsed)
	}
	if err := conn.Close(); err != nil {
		t.Fatal(err)
	}
	ctx2, cancel2 := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel2()
	if _, err := s.Writer().ExecContext(ctx2, "SELECT 1"); err != nil {
		t.Fatalf("writer unavailable after release: %v", err)
	}
}
