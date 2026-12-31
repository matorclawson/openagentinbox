use super::*;
pub fn letter(
    c: &Connection,
    id: &str,
    a: &str,
    parent: &str,
    subject: &str,
    body: &str,
    intent: &str,
) -> Result<i64> {
    let ts = now();
    let overflow = body.len() > blob::LIMIT;
    let preview = body.chars().take(512).collect::<String>();
    let inline = if overflow { "" } else { body };
    let priority = if intent == "urgent" { 0 } else { 1 };
    c.execute("INSERT INTO messages(id,sender,conversation_id,parent_id,subject,priority,created_at,bytes,preview,body,final,created_text,display_body) VALUES(?,?,'',?,?,?,?,?,?,?,0,strftime('%Y-%m-%dT%H:%M:%fZ',? / 1000.0,'unixepoch'),?)",params![id,a,parent,subject,priority,ts,body.len() as i64,body.chars().take(160).collect::<String>(),inline.as_bytes(),ts,if overflow{&preview}else{body}])?;
    let seq = c.last_insert_rowid();
    if overflow {
        blob::attach(c, id, "body", body.as_bytes())?;
        c.execute(
            "INSERT INTO overflow_search(rowid,subject,sender,body) VALUES(?,?,?,?)",
            params![seq, subject, a, body],
        )?;
    }
    Ok(seq)
}
pub fn deliver(c: &Connection, seq: i64, id: &str, to: &str, intent: &str, due: i64) -> Result<()> {
    c.execute("INSERT INTO deliveries(seat,seq,accepted_at,delivered_at,owed,priority,created_at) SELECT ?,seq,created_at,created_at,?,priority,created_at FROM messages WHERE seq=?",params![to,intent!="fyi",seq])?;
    c.execute(
        "INSERT INTO mail_receipts(id,seat,state,due) VALUES(?,?,?,nullif(?,0))",
        params![id, to, if intent == "fyi" { "fyi" } else { "pending" }, due],
    )?;
    if intent != "fyi" {
        c.execute(
            "INSERT INTO ownership(id,seat,assignee) VALUES(?,?,?)",
            [id, to, to],
        )?;
    }
    Ok(())
}
pub fn guard(c: &Connection, a: &str, id: &str, v: &V) -> Result<()> {
    let own: Option<(String, i64)> = c
        .query_row(
            "SELECT assignee,revision FROM ownership WHERE id=? AND seat=?",
            [id, a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((who, rev)) = own {
        if who != a || v["revision"].as_i64().unwrap_or(1) != rev {
            return Err(CONFLICT);
        }
    }
    Ok(())
}
