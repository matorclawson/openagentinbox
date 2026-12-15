package main

import "testing"

func TestAgyIdleInput(t *testing.T) {
	cases := []struct {
		name, screen, want string
		fail               bool
	}{
		{"empty", "old\n> old history\n───\n\x1b[94m>\x1b[39m\n───\n? for shortcuts", "", false},
		{"space after prompt", "───\n> \n───\n? for shortcuts", "", true},
		{"nonbreaking space after prompt", "───\n> \n───\n? for shortcuts", "", true},
		{"typed", "───\n> human draft\n───\n? for shortcuts", "human draft", false},
		{"task tray deferred", "───\n>\n───\n● [12:00:00] task running\n? for shortcuts", "", true},
		{"permission overlay", "───\n>\n───\nPermission required: Allow?\n? for shortcuts", "", true},
		{"duplicate footer", "───\n>\n───\n? for shortcuts\n? for shortcuts", "", true},
		{"embedded footer", "───\n>\n───\nother ? for shortcuts", "", true},
		{"malformed divider", "───\n>\n─── overlay\n? for shortcuts", "", true},
		{"trailing content", "───\n>\n───\n? for shortcuts\noverlay", "", true},
		{"unsupported escape", "───\n>\x1b[2K\n───\n? for shortcuts", "", true},
		{"busy", "───\n>\n───\nesc to cancel\n? for shortcuts", "", true},
		{"modal", "───\n>\n───\nesc back\n? for shortcuts", "", true},
		{"no prompt", "───\n\n───\n? for shortcuts", "", true},
		{"no footer", "───\n>\n───", "", true},
		{"multiple", "───\n> one\n> two\n───\n? for shortcuts", "", true},
		{"wrapped", "───\n> first\nsecond\n───\n? for shortcuts", "", true},
		{"dim text", "───\n> \x1b[2mpossible human\x1b[0m\n───\n? for shortcuts", "possible human", false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, err := agyIdleInput(tc.screen)
			if (err != nil) != tc.fail || got != tc.want {
				t.Fatalf("got %q, %v", got, err)
			}
		})
	}
}
