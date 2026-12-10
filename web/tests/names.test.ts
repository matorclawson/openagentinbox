import assert from "node:assert/strict";
import test from "node:test";
import { parseNames } from "../app/names.ts";

test("names may be separated by commas, spaces or new lines", () => {
  assert.deepEqual(parseNames(" a-1, b.2  c_3\nd\r\n\te,,f, \n").names, ["a-1", "b.2", "c_3", "d", "e", "f"]);
  assert.deepEqual(parseNames(" ,\n "), { names: [], invalid: [] });
});

test("a repeated name counts once", () => {
  assert.deepEqual(parseNames("reviewer reviewer,reviewer").names, ["reviewer"]);
});

test("names the server would refuse are reported, not sent", () => {
  const long = "a".repeat(65);
  assert.deepEqual(parseNames("ok Upper -lead .dot semi;colon " + long), {
    names: ["ok"],
    invalid: ["Upper", "-lead", ".dot", "semi;colon", long],
  });
  assert.deepEqual(parseNames("a".repeat(64)).invalid, []);
});
