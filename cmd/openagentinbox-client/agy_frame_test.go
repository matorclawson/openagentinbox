package main

import "testing"

func TestAgyIdleInput(t *testing.T) {
	cases := []struct {
		name, screen, want string
		fail               bool
	}{
		{"empty", "old\n> old history\n───\n\x1b[94m>\x1b[39m \n───\n? for shortcuts", "", false},
		{"typed", "───\n> human draft\n───\n? for shortcuts", "human draft", false},
		{"task tray", "───\n>\n───\n● [12:00:00] task running\n? for shortcuts", "", false},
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
