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

// This characterizes a context deadline while another connection owns the
// SQLite write lock. It reports duration; it does not assert a hard bound.
func TestWriterSQLiteLockWaitCancellationAudit(t *testing.T) {
	path := filepath.Join(t.TempDir(), "lock.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	other, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer other.Close()
	tx, err := other.Writer().Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	start := time.Now()
	_, err = s.Writer().ExecContext(ctx, "UPDATE deliveries SET noticed_at=1 WHERE seat='missing'")
	t.Logf("contended operation: elapsed=%s err=%v", time.Since(start), err)
	if err == nil || !errors.Is(ctx.Err(), context.DeadlineExceeded) {
		t.Fatalf("contended write did not reach deadline: err=%v context=%v", err, ctx.Err())
	}
	if err := tx.Rollback(); err != nil {
		t.Fatal(err)
	}
	ctx2, cancel2 := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel2()
	if _, err := s.Writer().ExecContext(ctx2, "UPDATE deliveries SET noticed_at=1 WHERE seat='missing'"); err != nil {
		t.Fatalf("write after lock release: %v", err)
	}
}

// This observes cancellation during a read-only recursive statement, not
// cancellation during a write, commit, rollback, or trigger execution.
func TestSQLiteStatementCancellationAudit(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "statement.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	start := time.Now()
	var sum int64
	err = s.Writer().QueryRowContext(ctx, `WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000000) SELECT sum(x) FROM n`).Scan(&sum)
	t.Logf("recursive statement: elapsed=%s err=%v", time.Since(start), err)
	if err == nil || !errors.Is(ctx.Err(), context.DeadlineExceeded) {
		t.Fatalf("statement did not reach deadline: value=%d err=%v context=%v", sum, err, ctx.Err())
	}
	ctx2, cancel2 := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel2()
	if err := s.Writer().QueryRowContext(ctx2, "SELECT 1").Scan(&sum); err != nil || sum != 1 {
		t.Fatalf("writer after cancellation: value=%d err=%v", sum, err)
	}
}
