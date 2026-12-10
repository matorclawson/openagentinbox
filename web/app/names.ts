// The server's rule for an inbox name (internal/console/server.go, nameRE).
export const NAME_RULE = /^[a-z0-9][a-z0-9._-]{0,63}$/;

/** Names as people paste them: separated by commas, spaces or new lines, repeats counted once. */
export function parseNames(text: string) {
  const words = [...new Set(text.split(/[\s,]+/).filter(Boolean))];
  return {
    names: words.filter(w => NAME_RULE.test(w)),
    invalid: words.filter(w => !NAME_RULE.test(w)),
  };
}
