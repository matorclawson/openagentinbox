import test from "node:test";
import assert from "node:assert/strict";
import {fuzzyFilter, fuzzyScore} from "../app/fuzzy.ts";

test("fuzzy search needs every character in order and ranks direct matches first", () => {
  assert.equal(fuzzyScore("xyz", "researcher"), null);
  assert.equal(fuzzyScore("hr", "researcher") === null, false);
  assert.equal(fuzzyScore("rs", "sr"), null);
  assert.deepEqual(fuzzyFilter("set", ["Sent", "Agent settings", "Settings"], v => v), ["Settings", "Agent settings", "Sent"]);
  assert.deepEqual(fuzzyFilter("st", ["Sent", "Settings"], v => v), ["Settings", "Sent"]);
  assert.deepEqual(fuzzyFilter("", ["b", "a"], v => v), ["b", "a"]);
});
