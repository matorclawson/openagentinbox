package deliverystore

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"testing"
	"time"

	"modernc.org/sqlite"
)

// Characterizes lock waits; elapsed times are observations, not hard bounds.
func TestSQLiteBusyTimeoutComparisonAudit(t *testing.T) {
	for _, ms := range []int{50, 500} {
		for repetition := 0; repetition < 2; repetition++ {
			t.Run(fmt.Sprintf("timeout_%d_repeat_%d", ms, repetition), func(t *testing.T) {
				path := filepath.Join(t.TempDir(), "compare.db")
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
				conn, err := s.Writer().Conn(context.Background())
				if err != nil {
					t.Fatal(err)
				}
				defer conn.Close()
				if _, err := conn.ExecContext(context.Background(), "CREATE TABLE audit_busy (id INTEGER PRIMARY KEY, value INTEGER NOT NULL); INSERT INTO audit_busy VALUES (1, 0)"); err != nil {
					t.Fatal(err)
				}
				if _, err := conn.ExecContext(context.Background(), fmt.Sprintf("PRAGMA busy_timeout=%d", ms)); err != nil {
					t.Fatal(err)
				}
				var effective int
				if err := conn.QueryRowContext(context.Background(), "PRAGMA busy_timeout").Scan(&effective); err != nil || effective != ms {
					t.Fatalf("timeout=%d err=%v", effective, err)
				}
				tx, err := other.Writer().Begin()
				if err != nil {
					t.Fatal(err)
				}
				defer tx.Rollback()
				ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
				start := time.Now()
				_, err = conn.ExecContext(ctx, "UPDATE audit_busy SET value=1 WHERE id=1")
				elapsed := time.Since(start)
				ctxErr := ctx.Err()
				cancel()
				t.Logf("effective=%d elapsed=%s err=%v context=%v", effective, elapsed, err, ctxErr)
				if err == nil {
					t.Fatal("contended update unexpectedly succeeded")
				}
				var sqliteErr *sqlite.Error
				if !errors.Is(err, context.DeadlineExceeded) && !(errors.As(err, &sqliteErr) && sqliteErr.Code()&0xff == 5) {
					t.Fatalf("unexpected contended update error: %v", err)
				}
				if err := tx.Rollback(); err != nil {
					t.Fatal(err)
				}
				var value int
				if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_busy WHERE id=1").Scan(&value); err != nil || value != 0 {
					t.Fatalf("value=%d err=%v", value, err)
				}
				if _, err := conn.ExecContext(context.Background(), "UPDATE audit_busy SET value=2 WHERE id=1"); err != nil {
					t.Fatalf("uncontended update: %v", err)
				}
				if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_busy WHERE id=1").Scan(&value); err != nil || value != 2 {
					t.Fatalf("after recovery: value=%d err=%v", value, err)
				}
			})
		}
	}
}

// The probe confirms contention, but the release update has no instrumented
// SQLite entry point; scheduling can delay its entry until after rollback.
func TestSQLiteBusyTimeoutControlsAudit(t *testing.T) {
	path := filepath.Join(t.TempDir(), "controls.db")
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
	conn, err := s.Writer().Conn(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.ExecContext(context.Background(), "CREATE TABLE audit_controls (id INTEGER PRIMARY KEY, value INTEGER NOT NULL); INSERT INTO audit_controls VALUES (1, 0)"); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.ExecContext(context.Background(), "PRAGMA busy_timeout=1000"); err != nil {
		t.Fatal(err)
	}
	var effective int
	if err := conn.QueryRowContext(context.Background(), "PRAGMA busy_timeout").Scan(&effective); err != nil || effective != 1000 {
		t.Fatalf("timeout=%d err=%v", effective, err)
	}
	tx, err := other.Writer().Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	cancelled, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := conn.ExecContext(cancelled, "UPDATE audit_controls SET value=1 WHERE id=1"); !errors.Is(err, context.Canceled) {
		t.Fatalf("pre-cancelled update: %v", err)
	}
	var value int
	if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_controls WHERE id=1").Scan(&value); err != nil || value != 0 {
		t.Fatalf("after cancellation: value=%d err=%v", value, err)
	}
	// Establish actual contention immediately before the release control.
	if _, err := conn.ExecContext(context.Background(), "PRAGMA busy_timeout=50"); err != nil {
		t.Fatal(err)
	}
	_, err = conn.ExecContext(context.Background(), "UPDATE audit_controls SET value=1 WHERE id=1")
	var sqliteErr *sqlite.Error
	if !errors.As(err, &sqliteErr) || sqliteErr.Code()&0xff != 5 {
		t.Fatalf("contention probe: %v", err)
	}
	if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_controls WHERE id=1").Scan(&value); err != nil || value != 0 {
		t.Fatalf("after contention probe: value=%d err=%v", value, err)
	}
	if _, err := conn.ExecContext(context.Background(), "PRAGMA busy_timeout=1000"); err != nil {
		t.Fatal(err)
	}
	if err := conn.QueryRowContext(context.Background(), "PRAGMA busy_timeout").Scan(&effective); err != nil || effective != 1000 {
		t.Fatalf("release timeout=%d err=%v", effective, err)
	}
	ctx, done := context.WithTimeout(context.Background(), 3*time.Second)
	defer done()
	start := time.Now()
	started := make(chan struct{})
	result := make(chan error, 1)
	go func() {
		close(started)
		_, err := conn.ExecContext(ctx, "UPDATE audit_controls SET value=2 WHERE id=1")
		result <- err
	}()
	<-started
	select {
	case err := <-result:
		t.Fatalf("update returned before lock release: %v", err)
	case <-time.After(100 * time.Millisecond):
	}
	if err := tx.Rollback(); err != nil {
		t.Fatalf("release: %v", err)
	}
	err = <-result
	t.Logf("early release: elapsed=%s err=%v", time.Since(start), err)
	if err != nil {
		t.Fatalf("update after release: %v", err)
	}
	if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_controls WHERE id=1").Scan(&value); err != nil || value != 2 {
		t.Fatalf("after release: value=%d err=%v", value, err)
	}
}
