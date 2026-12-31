WITH hits(seq) AS (
    SELECT rowid FROM inbox_search WHERE inbox_search MATCH ?1 AND rowid BETWEEN ?3 AND ?4
    UNION ALL
    SELECT rowid FROM overflow_search WHERE overflow_search MATCH ?1 AND rowid BETWEEN ?3 AND ?4
    ORDER BY 1 DESC LIMIT {limit} OFFSET 0)
SELECT h.seq, CASE WHEN {visible} THEN (SELECT root FROM thread_members WHERE seq=h.seq) END
FROM hits h
