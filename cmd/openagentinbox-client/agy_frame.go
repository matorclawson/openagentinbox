package main

import (
	"errors"
	"regexp"
	"strings"
)

// agyIdleInput recognizes a single visible idle input frame. It does not send
// keys or make a capture and a later send atomic with human input.
func agyIdleInput(screen string) (string, error) {
	if len(screen) > 256<<10 {
		return "", errors.New("capture too large")
	}
	ansi := regexp.MustCompile(`\x1b\[[0-9;]*m`)
	screen = strings.ReplaceAll(ansi.ReplaceAllString(screen, ""), "\u00a0", " ")
	lines := strings.Split(screen, "\n")
	footer := -1
	for i, line := range lines {
		line = strings.TrimSpace(line)
		if strings.Contains(line, "esc to cancel") || strings.Contains(line, "esc back") || strings.Contains(line, "[y/n]") || strings.Contains(line, "Please run /login") || strings.Contains(line, "reached its time limit") {
			return "", errors.New("busy or blocked")
		}
		if strings.Contains(line, "? for shortcuts") {
			footer = i
		}
	}
	if footer < 0 {
		return "", errors.New("missing idle footer")
	}
	// Only the two nearest frame dividers before the footer may delimit input.
	var dividers []int
	for i := 0; i < footer; i++ {
		if strings.HasPrefix(strings.TrimSpace(lines[i]), "───") {
			dividers = append(dividers, i)
		}
	}
	if len(dividers) < 2 {
		return "", errors.New("missing frame")
	}
	start, end := dividers[len(dividers)-2], dividers[len(dividers)-1]
	var prompt string
	found := false
	for _, line := range lines[start+1 : end] {
		line = strings.TrimSpace(line)
		if strings.HasPrefix(line, ">") {
			if found {
				return "", errors.New("multiple prompts")
			}
			found = true
			prompt = strings.TrimSpace(strings.TrimPrefix(line, ">"))
		} else if line != "" {
			return "", errors.New("ambiguous frame")
		}
	}
	if !found {
		return "", errors.New("missing prompt")
	}
	return prompt, nil
}
