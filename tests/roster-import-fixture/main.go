// The roster contract uses a disposable store populated by the real importer.
package main

import (
	"log"
	"os"

	"github.com/rodriveracom/openagentinbox/internal/deliverystore"
)

func main() {
	if len(os.Args) != 2 {
		log.Fatal("usage: roster-import-fixture DATABASE")
	}
	s, err := deliverystore.Open(os.Args[1])
	if err != nil {
		log.Fatal(err)
	}
	defer s.Close()
	if err := s.MigrateSOR(); err != nil {
		log.Fatal(err)
	}
	_, err = s.Writer().Exec(`CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
CREATE TABLE mailbox_ids(box TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE);
CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT NOT NULL);
INSERT INTO agents VALUES ('sender','key'),('recipient','key');
INSERT INTO mailbox_ids VALUES ('sender','id-sender'),('recipient','id-recipient');
INSERT INTO addresses VALUES ('sender','sender',1),('recipient','recipient',1);`)
	if err != nil {
		log.Fatal(err)
	}
	_, _, err = s.ImportBatch([]deliverystore.ImportRow{{
		ID: "imported", Sender: "sender", CreatedMilli: 1700000003000, Body: []byte("fixture"),
		Deliveries: []deliverystore.ImportDelivery{{Seat: "recipient", CreatedMilli: 1700000009000, CreatedText: "2023-11-14T22:13:29Z"}},
	}})
	if err != nil {
		log.Fatal(err)
	}
}
