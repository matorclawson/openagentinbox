package mcprpc

import (
	"encoding/json"
	"testing"
)

func TestDecodeTakesNamesOnlyAsSpelled(t *testing.T) {
	good := []string{
		`{"jsonrpc":"2.0","id":1,"method":"ping"}`,
		`{"jsonrpc":"2.0","id":1e400,"method":"ping"}`,
		`{"jsonrpc":"2.0","method":"tools/call","params":{"name":"whoami","arguments":{"Any":"spelling","inside":{"X":1}}}}`,
	}
	for _, body := range good {
		var q Request
		if err := Decode([]byte(body), &q); err != nil {
			t.Errorf("%s: %v", body, err)
		}
	}
	bad := []string{
		`{"JSONRPC":"2.0","ID":1,"METHOD":"ping"}`,
		`{"jsonrpc":"2.0","id":1,"method":"tools/list","Method":"ping"}`,
		`{"jsonrpc":"2.0","method":"ping","extra":1}`,
		`{"jsonrpc":"2.0","method":"ping"} {}`,
	}
	for _, body := range bad {
		var q Request
		if err := Decode([]byte(body), &q); err == nil {
			t.Errorf("accepted %s", body)
		}
	}
	var c Call
	if err := Decode([]byte(`{"Name":"whoami","Arguments":{}}`), &c); err == nil {
		t.Error("accepted names spelled differently inside params")
	}
	if err := Decode([]byte(`{"name":"whoami","arguments":{},"_meta":{"Anything":1}}`), &c); err != nil {
		t.Errorf("a metadata map keeps its own keys: %v", err)
	}
	if err := Decode([]byte(`{"name":"whoami","arguments":{},"_meta":{"n":1e400}}`), &c); err != nil {
		t.Errorf("a number beyond float64 in a raw field is not the names check's to refuse: %v", err)
	}
	var raw json.RawMessage
	if err := Decode([]byte(`{"A":1}`), &raw); err != nil {
		t.Errorf("a raw message is not judged: %v", err)
	}
}
