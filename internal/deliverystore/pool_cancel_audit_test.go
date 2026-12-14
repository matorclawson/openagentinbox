package deliverystore

import (
	"context"
	"database/sql/driver"
	"sync"
	"sync/atomic"

	"errors"
	"modernc.org/sqlite"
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

var auditMarkerSetup sync.Once
var auditMarkerError error
var auditMarkerRun sync.Mutex
var auditMarkerState sync.Mutex
var auditMarkerEntered chan struct{}
var auditMarkerCurrent int64
var auditMarkerSerial atomic.Int64

// This observes cancellation during a read-only recursive statement, not
// cancellation during a write, commit, rollback, or trigger execution.
func TestSQLiteStatementCancellationAudit(t *testing.T) {
	auditMarkerRun.Lock()
	defer auditMarkerRun.Unlock()
	entered := make(chan struct{}, 1)
	auditMarkerState.Lock()
	auditMarkerEntered = entered
	runID := auditMarkerSerial.Add(1)
	auditMarkerCurrent = runID
	auditMarkerState.Unlock()
	defer func() {
		auditMarkerState.Lock()
		auditMarkerEntered = nil
		auditMarkerState.Unlock()
	}()
	auditMarkerSetup.Do(func() {
		auditMarkerError = sqlite.RegisterScalarFunction("audit_phase_marker", 2, func(_ *sqlite.FunctionContext, args []driver.Value) (driver.Value, error) {
			auditMarkerState.Lock()
			defer auditMarkerState.Unlock()
			if id, ok := args[1].(int64); ok && id == auditMarkerCurrent {
				select {
				case auditMarkerEntered <- struct{}{}:
				default:
				}
			}
			return args[0], nil
		})
	})
	if auditMarkerError != nil {
		t.Fatal(auditMarkerError)
	}

	s, err := Open(filepath.Join(t.TempDir(), "statement.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan error, 1)
	go func() {
		var sum int64
		done <- s.Writer().QueryRowContext(ctx, `WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000000) SELECT sum(audit_phase_marker(x, ?)) FROM n`, runID).Scan(&sum)
	}()
	select {
	case <-entered:
	case err := <-done:
		t.Fatalf("statement ended before marker: %v", err)
	case <-time.After(5 * time.Second):
		t.Fatal("statement did not reach marker")
	}
	start := time.Now()
	cancel()
	select {
	case err := <-done:
		t.Logf("statement returned after cancellation: elapsed=%s err=%v", time.Since(start), err)
		var sqliteErr *sqlite.Error
		if !errors.Is(err, context.Canceled) && !(errors.As(err, &sqliteErr) && sqliteErr.Code() == 9) {
			t.Fatalf("unexpected cancellation result: %v", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("statement did not return after cancellation")
	}
	ctx2, cancel2 := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel2()
	var value int
	if err := s.Writer().QueryRowContext(ctx2, "SELECT 1").Scan(&value); err != nil || value != 1 {
		t.Fatalf("writer after cancellation: value=%d err=%v", value, err)
	}
}
