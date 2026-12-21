package bridge

import (
    "os"
    "path/filepath"
    "testing"
)

// Losing metadata must not turn an existing ledger into a fresh ledger: that
// would abandon unstaged arrivals and allow a different mailbox to reuse items.
func TestReviewMissingMetadataFailsClosed(t *testing.T) {
    for _, changedIdentity := range []bool{false, true} {
        t.Run(map[bool]string{false: "same identity", true: "different identity"}[changedIdentity], func(t *testing.T) {
            dir := filepath.Join(t.TempDir(), "ledger")
            identity := Identity{Origin: "https://example.test", Seat: "worker", MailboxID: "mailbox-a"}
            ledger, err := Open(dir, identity, 10)
            if err != nil { t.Fatal(err) }
            if _, err := ledger.Stage(Item{MessageID: "message-a", Seq: 11, Thread: "thread-a", From: "sender"}); err != nil { t.Fatal(err) }
            if err := ledger.Close(); err != nil { t.Fatal(err) }
            if err := os.Remove(filepath.Join(dir, "meta.json")); err != nil { t.Fatal(err) }
            if changedIdentity { identity.MailboxID = "mailbox-b" }
            reopened, err := Open(dir, identity, 20)
            if err == nil {
                boundary := reopened.Boundary()
                reopened.Close()
                t.Fatalf("reopened ledger with missing metadata and boundary %d; must fail closed", boundary)
            }
        })
    }
}
