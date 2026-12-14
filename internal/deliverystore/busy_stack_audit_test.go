package deliverystore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"modernc.org/sqlite"
)

//go:noinline
func busyStackUpdateMarker(ctx context.Context, conn *sql.Conn) error {
	_, err := conn.ExecContext(ctx, "UPDATE audit_stack SET value=1 WHERE id=1")
	return err
}

func busyStackSeen() (bool, string) {
	buf := make([]byte, 1<<20)
	n := runtime.Stack(buf, true)
	if n == len(buf) {
		return false, "stack buffer full"
	}
	for _, stack := range strings.Split(string(buf[:n]), "\n\n") {
		if strings.Contains(stack, "busyStackUpdateMarker") && strings.Contains(stack, "_sqliteDefaultBusyCallback") {
			return true, stack
		}
	}
	return false, ""
}

func TestSQLiteBusyStackObservationAudit(t *testing.T) {
	for _, mode := range []string{"release", "held", "uncontended", "precancelled"} {
		t.Run(mode, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "stack.db")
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
			if _, err := conn.ExecContext(context.Background(), "CREATE TABLE audit_stack (id INTEGER PRIMARY KEY, value INTEGER NOT NULL); INSERT INTO audit_stack VALUES (1,0)"); err != nil {
				t.Fatal(err)
			}
			if _, err := conn.ExecContext(context.Background(), "PRAGMA busy_timeout=1200"); err != nil {
				t.Fatal(err)
			}
			var effective int
			if err := conn.QueryRowContext(context.Background(), "PRAGMA busy_timeout").Scan(&effective); err != nil || effective != 1200 {
				t.Fatalf("timeout=%d err=%v", effective, err)
			}
			t.Logf("effective busy timeout: %d ms", effective)
			var tx *sql.Tx
			if mode == "release" || mode == "held" || mode == "precancelled" {
				tx, err = other.Writer().Begin()
				if err != nil {
					t.Fatal(err)
				}
				defer tx.Rollback()
			}
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			if mode == "precancelled" {
				cancel()
			}
			result := make(chan error, 1)
			go func() { result <- busyStackUpdateMarker(ctx, conn) }()
			finished := false
			defer func() {
				if finished {
					return
				}
				cancel()
				cleaned := make(chan struct{})
				go func() {
					if tx != nil {
						_ = tx.Rollback()
					}
					<-result
					close(cleaned)
				}()
				select {
				case <-cleaned:
				case <-time.After(2 * time.Second):
					t.Error("worker did not stop within cleanup budget; process containment required")
				}
			}()
			seen := false
			deadline := time.NewTimer(3 * time.Second)
			defer deadline.Stop()
			poll := time.NewTicker(time.Millisecond)
			defer poll.Stop()
			var outcome error
			for !finished {
				select {
				case outcome = <-result:
					finished = true
				case <-poll.C:
					found, stack := busyStackSeen()
					if stack == "stack buffer full" {
						t.Log(stack)
						continue
					}
					if found && !seen {
						seen = true
						t.Logf("same goroutine marker and busy frame:\n%s", stack)
						if mode == "release" {
							if err := tx.Rollback(); err != nil {
								t.Fatal(err)
							}
						}
					}
				case <-deadline.C:
					t.Fatal("trial exceeded observation budget")
				}
			}
			t.Logf("mode=%s busy_frame=%v outcome=%v", mode, seen, outcome)
			if mode == "held" {
				var se *sqlite.Error
				if !errors.As(outcome, &se) || se.Code()&0xff != 5 {
					t.Fatalf("held outcome: %v", outcome)
				}
				if err := tx.Rollback(); err != nil {
					t.Fatal(err)
				}
			}
			if mode == "precancelled" {
				if !errors.Is(outcome, context.Canceled) {
					t.Fatalf("cancelled outcome: %v", outcome)
				}
				if err := tx.Rollback(); err != nil {
					t.Fatal(err)
				}
			}
			if (mode == "release" || mode == "uncontended") && outcome != nil {
				t.Fatalf("update: %v", outcome)
			}
			if (mode == "release" || mode == "held") != seen {
				t.Fatalf("busy observation inconclusive: mode=%s observed=%v", mode, seen)
			}
			var value int
			if err := other.Reader().QueryRowContext(context.Background(), "SELECT value FROM audit_stack WHERE id=1").Scan(&value); err != nil {
				t.Fatal(err)
			}
			want := 0
			if mode == "release" || mode == "uncontended" {
				want = 1
			}
			if value != want {
				t.Fatal(fmt.Sprintf("value=%d want=%d", value, want))
			}
		})
	}
}
