package deliverystore

import (
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

// This models the proposed selection; no clear handler exists yet.
func TestClearBoundLateImportSameCountCandidate(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	for _, id := range []string{"a", "b", "c", "d"} {
		seat := "reader"
		if id == "c" {
			seat = "other"
		}
		row := ImportRow{ID: id, Sender: "sender", Priority: 1, CreatedMilli: 1, Body: []byte(id), Deliveries: []ImportDelivery{{Seat: seat}}}
		if _, _, err := s.ImportBatch([]ImportRow{row}); err != nil {
			t.Fatal(err)
		}
	}
	var bound int64
	if err := s.db.QueryRow(`SELECT max(seq) FROM messages`).Scan(&bound); err != nil {
		t.Fatal(err)
	}
	selection := func() []string {
		rows, err := s.db.Query(`SELECT m.id FROM deliveries d JOIN messages m ON m.seq=d.seq WHERE d.seat=? AND d.seq<=? AND d.noticed_at IS NULL ORDER BY d.seq`, "reader", bound)
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		var ids []string
		for rows.Next() {
			var id string
			if err := rows.Scan(&id); err != nil {
				t.Fatal(err)
			}
			ids = append(ids, id)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		return ids
	}
	before := selection()
	if !reflect.DeepEqual(before, []string{"a", "b", "d"}) {
		t.Fatal(before)
	}
	if err := s.Notice("reader", "b", time.Now()); err != nil {
		t.Fatal(err)
	}
	row := ImportRow{ID: "c", Sender: "sender", Priority: 1, CreatedMilli: 1, Body: []byte("c"), Deliveries: []ImportDelivery{{Seat: "reader"}}}
	if _, _, err := s.ImportBatch([]ImportRow{row}); err != nil {
		t.Fatal(err)
	}
	after := selection()
	if !reflect.DeepEqual(after, []string{"a", "c", "d"}) {
		t.Fatal(after)
	}
	if len(before) != len(after) || before[0] != after[0] || before[len(before)-1] != after[len(after)-1] {
		t.Fatal(before, after)
	}
}

// Existing delivery keys do not identify an insertion across prune and import.
func TestClearCandidateDeliveryKeyReusedAfterPrune(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	row := ImportRow{ID: "m", Sender: "sender", Priority: 1, CreatedMilli: 1, Body: []byte("m"), Deliveries: []ImportDelivery{{Seat: "reader"}}}
	if _, _, err := s.ImportBatch([]ImportRow{row}); err != nil {
		t.Fatal(err)
	}
	var before int64
	if err := s.db.QueryRow(`SELECT seq FROM deliveries WHERE seat=?`, "reader").Scan(&before); err != nil {
		t.Fatal(err)
	}
	if n, err := s.PruneSeat("reader", nil); err != nil || n != 1 {
		t.Fatalf("prune: %d %v", n, err)
	}
	var count int
	if err := s.db.QueryRow(`SELECT count(*) FROM deliveries WHERE seat=?`, "reader").Scan(&count); err != nil || count != 0 {
		t.Fatalf("after prune: %d %v", count, err)
	}
	if _, _, err := s.ImportBatch([]ImportRow{row}); err != nil {
		t.Fatal(err)
	}
	var after int64
	if err := s.db.QueryRow(`SELECT seq FROM deliveries WHERE seat=?`, "reader").Scan(&after); err != nil {
		t.Fatal(err)
	}
	if before != after {
		t.Fatalf("delivery key changed: %d -> %d", before, after)
	}
}
