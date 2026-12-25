// Rank a name against what was typed: every typed character must appear in order.
// Lower is better; null means no match.
export function fuzzyScore(query: string, label: string): number | null {
  const needle = query.toLowerCase().replace(/\s+/g, "");
  const text = label.toLowerCase();
  if (!needle) return 0;
  const direct = text.indexOf(needle);
  if (direct >= 0) return direct;
  let at = -1, first = -1;
  for (const char of needle) {
    at = text.indexOf(char, at + 1);
    if (at < 0) return null;
    if (first < 0) first = at;
  }
  // Scattered matches sort after every direct one, tighter spans first.
  return 1000 + at - first;
}

export function fuzzyFilter<T>(query: string, items: T[], label: (item: T) => string): T[] {
  return items.map((item, index) => ({item, index, score: fuzzyScore(query, label(item))}))
    .filter(entry => entry.score !== null)
    .sort((a, b) => a.score! - b.score! || a.index - b.index)
    .map(entry => entry.item);
}
